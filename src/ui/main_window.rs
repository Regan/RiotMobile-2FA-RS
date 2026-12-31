use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    ClipboardItem, Context, Entity, Focusable, Render, Window, WindowControlArea, div, prelude::*,
    px,
};

use crate::core::auth_totp::{
    decode_seed, extract_seed, format_code_spaced, get_code, normalize_seed, remaining_in_period,
};
use crate::core::errors::describe_error;
use crate::core::legacy_import::{
    ImportAction, apply_import_plan, default_legacy_dir, inspect_legacy_source, plan_import,
    union_persistent_ids,
};
use crate::core::models::{Account, AppSettings, QrGeoInfo};
use crate::core::share::{export_account, import_account};
use crate::core::storage::AppStorage;
use crate::net::fcm::{FcmEvent, FcmServiceHandle, FcmStatus};
use crate::net::login_cdp::capture_riot_login;
use crate::net::riot_api::{
    RiotApiClient, is_email_mfa_enabled, is_valid_jwt, parse_qr_login, puuid_from_user,
    riot_id_from_user,
};
use crate::net::updater::{check_for_update, download_update, launch_swap};
use crate::platform::autostart::{is_autostart_enabled, set_autostart_enabled};
use crate::platform::notifications::show_toast_notification;
use crate::platform::window_ext::{hide_window, hwnd_from_gpui_window, show_and_focus_window};
use crate::ui::countdown_ring::countdown_ring;
use crate::ui::mfa_prompt_window::{
    MfaPromptWindow, PromptFinishedEvent, format_attempted_time,
};
use crate::ui::modals::{
    ActiveModal, ImportModalState, ImportTab, QrConfirmState, UpdateModalState,
    build_qr_account_choices, render_modal_overlay,
};
use crate::ui::qr_scanner_window::QrScannerWindow;
use crate::ui::scrollbar::{ScrollbarState, vertical_scrollbar};
use crate::ui::text_input::TextInput;
use crate::ui::theme;

const PUSH_TTL_SECS: i64 = 180;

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

pub struct MainWindow {
    storage: AppStorage,
    settings: AppSettings,
    api: RiotApiClient,
    runtime: tokio::runtime::Handle,
    fcm: FcmServiceHandle,

    accounts: Vec<Account>,
    cached_step: u64,
    cached_codes: Vec<String>,
    remaining_frac: f32,
    remaining_secs: u64,

    // Tray Companion interaction state
    filter_input: Entity<TextInput>,
    pub share_code_input: Entity<TextInput>,
    pub manual_name_input: Entity<TextInput>,
    pub manual_seed_input: Entity<TextInput>,
    scroll_state: ScrollbarState,
    pub import_scroll_state: ScrollbarState,
    filter_query: String,
    hovered_code_seed: Option<String>,
    pinned_code_seeds: HashSet<String>,
    open_menu_seed: Option<String>,

    // Runtime & status
    fcm_status: FcmStatus,
    window_visible: Arc<AtomicBool>,
    login_busy: bool,
    qr_busy: bool,
    active_prompt_suuids: HashSet<String>,
    prompt_done_tx: async_channel::Sender<PromptFinishedEvent>,
    legacy_banner_count: Option<usize>,

    // Toast & Modals
    toast_text: Option<String>,
    toast_deadline: Option<Instant>,
    modal: Option<ActiveModal>,
}

impl MainWindow {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        storage: AppStorage,
        api: RiotApiClient,
        runtime: tokio::runtime::Handle,
        fcm: FcmServiceHandle,
        fcm_rx: async_channel::Receiver<FcmEvent>,
        cmd_rx: async_channel::Receiver<AppCommand>,
        window_visible: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings = storage.load_settings();
        let accounts = storage.load_accounts().unwrap_or_else(|e| {
            tracing::error!("Failed to load encrypted accounts vault: {e}");
            Vec::new()
        });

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

        let weak_self = cx.entity().downgrade();
        let filter_input = cx.new(|cx| {
            let weak = weak_self.clone();
            TextInput::new("Filter accounts…", cx).with_on_change(move |val, _win, cx| {
                let q = val.to_string();
                let _ = weak.update(cx, |this, cx| {
                    this.filter_query = q;
                    cx.notify();
                });
            })
        });
        let share_code_input = cx.new(|cx| {
            TextInput::new("RIOT2FA1-...", cx).multiline(px(96.0))
        });
        let manual_name_input = cx.new(|cx| TextInput::new("GameName#TAG", cx));
        let manual_seed_input =
            cx.new(|cx| TextInput::new("JBSWY3DP... or otpauth://...", cx));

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
            let maybe_info = rt_upd
                .spawn(async move { check_for_update().await })
                .await
                .ok()
                .flatten();
            if let Some(info) = maybe_info {
                let _ = this.update(cx, |view, cx| {
                    if view.modal.is_none() {
                        view.modal = Some(ActiveModal::Update(UpdateModalState {
                            info,
                            downloading: false,
                            done_bytes: 0,
                            total_bytes: 0,
                            cancel_flag: Arc::new(AtomicBool::new(false)),
                        }));
                        cx.notify();
                    }
                });
            }
        })
        .detach();

        Self {
            storage,
            settings,
            api,
            runtime,
            fcm,
            accounts,
            cached_step: step,
            cached_codes,
            remaining_frac: frac,
            remaining_secs: secs,
            filter_input,
            share_code_input,
            manual_name_input,
            manual_seed_input,
            scroll_state: ScrollbarState::new(),
            import_scroll_state: ScrollbarState::new(),
            filter_query: String::new(),
            hovered_code_seed: None,
            pinned_code_seeds: HashSet::new(),
            open_menu_seed: None,
            fcm_status: FcmStatus::Connecting,
            window_visible,
            login_busy: false,
            qr_busy: false,
            active_prompt_suuids: HashSet::new(),
            prompt_done_tx,
            legacy_banner_count,
            toast_text: None,
            toast_deadline: None,
            modal: None,
        }
    }

    pub fn has_existing_fcm_creds(&self) -> bool {
        self.storage.has_fcm_credentials() && !self.accounts.is_empty()
    }

    fn on_tick(&mut self, cx: &mut Context<Self>) {
        let (step, frac, secs) = remaining_in_period();
        self.remaining_frac = frac;
        self.remaining_secs = secs;
        if step != self.cached_step {
            self.cached_step = step;
            self.cached_codes = compute_codes(&self.accounts);
        }
        if let Some(deadline) = self.toast_deadline {
            if Instant::now() >= deadline {
                self.toast_text = None;
                self.toast_deadline = None;
            }
        }
        cx.notify();
    }

    pub fn show_toast(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.toast_text = Some(text.into());
        self.toast_deadline = Some(Instant::now() + Duration::from_millis(2000));
        cx.notify();
    }

    fn persist_accounts(&mut self) {
        if let Err(e) = self.storage.save_accounts(&self.accounts) {
            tracing::error!("Failed to save encrypted vault: {e}");
            self.modal = Some(ActiveModal::Error {
                title: "Save failed".to_string(),
                message: "Could not write the encrypted vault to disk.".to_string(),
                details: describe_error(&e),
                expanded: false,
                copied: false,
            });
        }
        self.cached_codes = compute_codes(&self.accounts);
        if !self.accounts.is_empty() {
            self.legacy_banner_count = None;
        }
    }

    fn hide_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_visible.store(false, Ordering::Relaxed);
        self.open_menu_seed = None;
        if let Some(hwnd) = hwnd_from_gpui_window(window) {
            hide_window(hwnd);
        }
        if !self.settings.tray_hint_shown {
            self.settings.tray_hint_shown = true;
            let _ = self.storage.save_settings(&self.settings);
            show_toast_notification(
                "RiotMobile-2FA-RS",
                "Still running in the system tray — login approval prompts will arrive here.",
            );
        }
        cx.notify();
    }

    fn restore_from_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_visible.store(true, Ordering::Relaxed);
        if let Some(hwnd) = hwnd_from_gpui_window(window) {
            show_and_focus_window(hwnd);
        }
        self.on_tick(cx);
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
                self.fcm.stop();
                cx.quit();
            }
        }
    }

    fn handle_fcm_event(&mut self, evt: FcmEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match evt {
            FcmEvent::StatusChanged(st) => {
                self.fcm_status = st;
                cx.notify();
            }
            FcmEvent::TokenReady(_) => {}
            FcmEvent::PushReceived(push) => {
                let Some(puuid) = push.puuid.as_deref() else {
                    tracing::warn!("Incoming push missing puuid — dropped");
                    return;
                };
                let Some(account) = self
                    .accounts
                    .iter()
                    .find(|a| a.puuid.as_deref() == Some(puuid))
                    .cloned()
                else {
                    tracing::warn!("Incoming push puuid={puuid} matched no stored account");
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
                if let Some(suuid) = push.suuid.as_ref() {
                    if !self.active_prompt_suuids.insert(suuid.clone()) {
                        tracing::debug!("Dropped duplicate push for active suuid={suuid}");
                        return;
                    }
                }

                show_toast_notification(
                    "Riot login attempt",
                    &format!(
                        "Approve or deny the login for {}.",
                        push.display_riot_id(&account.name)
                    ),
                );

                MfaPromptWindow::open(
                    push,
                    account,
                    self.api.clone(),
                    self.runtime.clone(),
                    self.prompt_done_tx.clone(),
                    cx,
                );
            }
        }
    }

    fn handle_prompt_finished(&mut self, evt: PromptFinishedEvent, cx: &mut Context<Self>) {
        match evt {
            PromptFinishedEvent::Handled { suuid, outcome } => {
                if let Some(s) = suuid {
                    self.active_prompt_suuids.remove(&s);
                }
                if self.window_visible.load(Ordering::Relaxed) {
                    self.show_toast(format!("Login {outcome}"), cx);
                }
            }
            PromptFinishedEvent::Dismissed { suuid } => {
                if let Some(s) = suuid {
                    self.active_prompt_suuids.remove(&s);
                }
            }
        }
    }

    // -------------------------------------------------------------------------
    // Add Account via Zero-Bundle System Chromium CDP Login
    // -------------------------------------------------------------------------

    fn start_add_via_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.login_busy {
            return;
        }
        self.login_busy = true;
        self.open_menu_seed = None;
        self.show_toast("Browser opened — sign in there to add your account", cx);

        let api = self.api.clone();
        let fcm = self.fcm.clone();
        let rt = self.runtime.clone();
        let custom_browser = self.settings.custom_browser_path.clone();
        let auto_remember = self.settings.auto_tick_rememberme;
        let cancel = Arc::new(AtomicBool::new(false));

        cx.spawn_in(window, async move |this, cx| {
            let outcome = rt
                .spawn(async move {
                    run_riot_login_pipeline(api, fcm, custom_browser, auto_remember, cancel).await
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                view.login_busy = false;
                match outcome {
                    Ok(LoginOutcome::Cancelled) => {
                        cx.notify();
                    }
                    Ok(LoginOutcome::Error {
                        title,
                        message,
                        details,
                    }) => {
                        view.modal = Some(ActiveModal::Error {
                            title,
                            message,
                            details,
                            expanded: false,
                            copied: false,
                        });
                        cx.notify();
                    }
                    Ok(LoginOutcome::EmailMfaRequired) => {
                        view.modal = Some(ActiveModal::Notice {
                            title: "Email 2FA Required".to_string(),
                            message: "You must enable email-based Multi-Factor Authentication on your Riot account before adding it here.\n\nTurn it on at account.riotgames.com (Security → Multi-factor authentication), then try again.".to_string(),
                            is_warning: true,
                        });
                        cx.notify();
                    }
                    Ok(LoginOutcome::Success {
                        account,
                        warn,
                        push_note,
                    }) => {
                        let short_session = account.has_sso() && account.sso_expires.is_none();
                        let acct_name = account.name.clone();
                        view.accounts.push(account);
                        view.persist_accounts();

                        let mut msg = format!("2FA added & encrypted for {acct_name}{push_note}");
                        if let Some(w) = warn {
                            msg.push_str(&format!("\n\nWarning: {w}"));
                        }
                        if short_session {
                            msg.push_str("\n\nNote: Riot issued a short session (\"Stay signed in\" was off). Codes keep working, but QR sign-in may expire in a few days.");
                        }
                        view.modal = Some(ActiveModal::Notice {
                            title: if short_session {
                                "Added (Short Sign-In)".to_string()
                            } else {
                                "Account Added".to_string()
                            },
                            message: msg,
                            is_warning: short_session,
                        });
                        cx.notify();
                    }
                    Err(join_err) => {
                        view.modal = Some(ActiveModal::Error {
                            title: "Login Failed".to_string(),
                            message: "The background login task failed unexpectedly.".to_string(),
                            details: join_err.to_string(),
                            expanded: false,
                            copied: false,
                        });
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // QR Code Scanning & Sign-In Flow
    // -------------------------------------------------------------------------

    fn start_qr_scan(
        &mut self,
        prebound_account_idx: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.qr_busy {
            return;
        }
        if prebound_account_idx.is_none()
            && !self.accounts.iter().any(Account::has_qr_capability)
        {
            self.modal = Some(ActiveModal::Notice {
                title: "No Usable Account".to_string(),
                message: "QR sign-in requires an account added with Riot login (or imported with an SSO session).".to_string(),
                is_warning: true,
            });
            cx.notify();
            return;
        }

        self.qr_busy = true;
        self.open_menu_seed = None;
        let (tx, rx) = async_channel::bounded(1);
        QrScannerWindow::open(self.runtime.clone(), tx, cx);

        cx.spawn_in(window, async move |this, cx| {
            let scanned = rx.recv().await.ok().flatten();
            let _ = this.update_in(cx, |view, window, cx| {
                view.qr_busy = false;
                let Some(qr_text) = scanned else {
                    cx.notify();
                    return;
                };
                let Some((suuid, cluster)) = parse_qr_login(&qr_text) else {
                    view.modal = Some(ActiveModal::Notice {
                        title: "Not a Riot QR".to_string(),
                        message: "That QR code isn't a Riot sign-in code.".to_string(),
                        is_warning: true,
                    });
                    cx.notify();
                    return;
                };

                if let Some(idx) = prebound_account_idx {
                    view.begin_qr_session_fetch(idx, suuid, cluster, window, cx);
                } else {
                    let choices = build_qr_account_choices(&view.accounts);
                    if choices.is_empty() {
                        view.modal = Some(ActiveModal::Notice {
                            title: "No Usable Account".to_string(),
                            message: "QR sign-in needs an account with a saved Riot login session.".to_string(),
                            is_warning: true,
                        });
                    } else {
                        view.modal = Some(ActiveModal::AccountPicker {
                            suuid,
                            cluster,
                            choices,
                        });
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn begin_qr_session_fetch(
        &mut self,
        account_idx: usize,
        suuid: String,
        cluster: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(account) = self.accounts.get(account_idx).cloned() else {
            return;
        };
        self.modal = None;
        self.show_toast("Checking QR sign-in request…", cx);

        let api = self.api.clone();
        let rt = self.runtime.clone();
        let suuid_req = suuid.clone();
        let cluster_req = cluster.clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = rt
                .spawn(async move {
                    let mut sso = account.sso.clone().unwrap_or_default();
                    let mut token = None;
                    let mut rotated = false;

                    if sso.get("ssid").is_some_and(|v| !v.is_empty()) {
                        if let Ok(Some(fresh)) = api.mint_access_token(&mut sso).await {
                            token = Some(fresh);
                            rotated = true;
                        }
                    }
                    if token.is_none() {
                        if let Some(cached) = account.access_token.as_deref() {
                            if is_valid_jwt(cached) {
                                token = Some(cached.to_string());
                            }
                        }
                    }
                    let Some(access_token) = token else {
                        return Ok(QrFetchResult::SessionExpired);
                    };

                    let info = api
                        .qr_session_info(&access_token, &suuid_req, &cluster_req)
                        .await?;
                    let geo = QrGeoInfo::from_session_info(&info);
                    let maps_url = match (&geo.lat, &geo.lon) {
                        (Some(lat), Some(lon)) => {
                            Some(format!("https://www.google.com/maps?q={lat},{lon}"))
                        }
                        _ => None,
                    };
                    let location_text = match (&geo.lat, &geo.lon) {
                        (Some(lat), Some(lon)) => api
                            .reverse_geocode(lat, lon)
                            .await
                            .unwrap_or_else(|| format!("{lat}, {lon}")),
                        _ => "Unknown".to_string(),
                    };
                    let time_text = geo
                        .timestamp_ms
                        .map(|ms| format_attempted_time(Some(ms)));

                    Ok::<_, anyhow::Error>(QrFetchResult::Ready {
                        access_token,
                        rotated_sso: rotated.then_some(sso),
                        location_text,
                        maps_url,
                        time_text,
                    })
                })
                .await;

            let _ = this.update(cx, |view, cx| match res {
                Ok(Ok(QrFetchResult::SessionExpired)) => {
                    let name = view
                        .accounts
                        .get(account_idx)
                        .map(|a| a.name.clone())
                        .unwrap_or_else(|| "this account".to_string());
                    view.modal = Some(ActiveModal::Notice {
                        title: "Session Expired".to_string(),
                        message: format!(
                            "Couldn't refresh the session for {name}. Remove and re-add the account via Riot login."
                        ),
                        is_warning: true,
                    });
                    cx.notify();
                }
                Ok(Ok(QrFetchResult::Ready {
                    access_token,
                    rotated_sso,
                    location_text,
                    maps_url,
                    time_text,
                })) => {
                    // Immediately persist rotated SSO cookies & refreshed access_token!
                    if let Some(slot) = view.accounts.get_mut(account_idx) {
                        if let Some(new_sso) = rotated_sso {
                            slot.sso = Some(new_sso);
                        }
                        slot.access_token = Some(access_token.clone());
                        let name = slot.name.clone();
                        view.persist_accounts();
                        view.modal = Some(ActiveModal::QrConfirm(QrConfirmState {
                            account_name: name,
                            access_token,
                            suuid,
                            cluster,
                            location_text,
                            maps_url,
                            time_text,
                            busy: false,
                        }));
                    }
                    cx.notify();
                }
                Ok(Err(err)) => {
                    view.modal = Some(ActiveModal::Error {
                        title: "QR Sign-In Error".to_string(),
                        message: "Could not load the sign-in request.".to_string(),
                        details: describe_error(&err),
                        expanded: false,
                        copied: false,
                    });
                    cx.notify();
                }
                Err(e) => {
                    view.modal = Some(ActiveModal::Error {
                        title: "QR Sign-In Error".to_string(),
                        message: e.to_string(),
                        details: String::new(),
                        expanded: false,
                        copied: false,
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn approve_qr_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ActiveModal::QrConfirm(state)) = self.modal.as_mut() else {
            return;
        };
        if state.busy {
            return;
        }
        state.busy = true;
        let token = state.access_token.clone();
        let suuid = state.suuid.clone();
        let cluster = state.cluster.clone();
        let acct_name = state.account_name.clone();
        cx.notify();

        let api = self.api.clone();
        let rt = self.runtime.clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = rt
                .spawn(async move { api.qr_approve(&token, &suuid, &cluster, true).await })
                .await;

            let _ = this.update(cx, |view, cx| match res {
                Ok(Ok(body)) => {
                    let ok = body.get("success").and_then(|v| v.as_bool()) == Some(true)
                        || body.as_object().is_some_and(|m| m.is_empty());
                    if ok {
                        view.modal = None;
                        view.show_toast(format!("Signed in {acct_name} ✓"), cx);
                    } else {
                        view.modal = Some(ActiveModal::Error {
                            title: "Sign-In Not Confirmed".to_string(),
                            message: "Riot did not confirm the QR sign-in.".to_string(),
                            details: format!("Riot returned:\n{body}"),
                            expanded: false,
                            copied: false,
                        });
                    }
                    cx.notify();
                }
                Ok(Err(err)) => {
                    view.modal = Some(ActiveModal::Error {
                        title: "QR Sign-In Failed".to_string(),
                        message: err.to_string(),
                        details: describe_error(&err),
                        expanded: false,
                        copied: false,
                    });
                    cx.notify();
                }
                Err(e) => {
                    view.modal = Some(ActiveModal::Error {
                        title: "QR Sign-In Failed".to_string(),
                        message: e.to_string(),
                        details: String::new(),
                        expanded: false,
                        copied: false,
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // Import (From Riot2FA Python, Share Code, Manual Seed) & Share
    // -------------------------------------------------------------------------

    pub fn open_import_modal(
        &mut self,
        tab: ImportTab,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_menu_seed = None;
        self.share_code_input.update(cx, |inp, cx| inp.clear(cx));
        self.manual_name_input.update(cx, |inp, cx| inp.clear(cx));
        self.manual_seed_input.update(cx, |inp, cx| inp.clear(cx));

        let default_dir = default_legacy_dir();
        let mut state = ImportModalState {
            tab,
            source_path: default_dir.clone(),
            inspection: None,
            legacy_error: None,
            plan_rows: Vec::new(),
            migrate_fcm: false,
            status_error: None,
        };

        if let Some(dir) = default_dir {
            self.populate_legacy_preview(&mut state, dir);
        } else {
            state.legacy_error = Some("APPDATA path unavailable. Click Browse… to choose accounts.json.".to_string());
        }

        self.modal = Some(ActiveModal::Import(state));
        cx.notify();
    }

    fn populate_legacy_preview(&self, state: &mut ImportModalState, path: PathBuf) {
        state.source_path = Some(path.clone());
        match inspect_legacy_source(&path) {
            Ok(inspection) => {
                state.plan_rows = plan_import(&self.accounts, &inspection.accounts);
                // Safe default: auto-check FCM migration only when vault has no existing accounts yet
                state.migrate_fcm =
                    inspection.fcm_credentials.is_some() && !self.has_existing_fcm_creds();
                state.inspection = Some(inspection);
                state.legacy_error = None;
            }
            Err(err) => {
                state.inspection = None;
                state.plan_rows.clear();
                state.migrate_fcm = false;
                state.legacy_error = Some(format!(
                    "No Riot2FA data found here ({err}). Click Browse… to select an accounts.json file."
                ));
            }
        }
    }

    pub fn switch_import_tab(&mut self, tab: ImportTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
            state.tab = tab;
            state.status_error = None;
            match tab {
                ImportTab::ShareCode => {
                    let fh = self.share_code_input.focus_handle(cx);
                    window.focus(&fh, cx);
                }
                ImportTab::Manual => {
                    let fh = self.manual_name_input.focus_handle(cx);
                    window.focus(&fh, cx);
                }
                ImportTab::Legacy => {}
            }
            cx.notify();
        }
    }

    pub fn browse_legacy_file(&mut self, cx: &mut Context<Self>) {
        let start = default_legacy_dir().filter(|p| p.exists());
        let mut dialog = rfd::FileDialog::new()
            .set_title("Select Riot2FA accounts.json")
            .add_filter("JSON files", &["json"]);
        if let Some(dir) = start {
            dialog = dialog.set_directory(dir);
        }
        if let Some(chosen) = dialog.pick_file() {
            let mut next_state = match self.modal.clone() {
                Some(ActiveModal::Import(s)) => s,
                _ => return,
            };
            self.populate_legacy_preview(&mut next_state, chosen);
            self.modal = Some(ActiveModal::Import(next_state));
            cx.notify();
        }
    }

    pub fn cycle_import_row_action(&mut self, row_idx: usize, cx: &mut Context<Self>) {
        if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
            if let Some(row) = state.plan_rows.get_mut(row_idx) {
                let choices = ImportAction::available_for(&row.kind);
                if let Some(pos) = choices.iter().position(|&a| a == row.action) {
                    row.action = choices[(pos + 1) % choices.len()];
                }
            }
            cx.notify();
        }
    }

    pub fn toggle_import_migrate_fcm(&mut self, cx: &mut Context<Self>) {
        if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
            state.migrate_fcm = !state.migrate_fcm;
            cx.notify();
        }
    }

    pub fn apply_legacy_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ActiveModal::Import(state)) = self.modal.clone() else {
            return;
        };
        let (updated_accounts, summary) = apply_import_plan(&self.accounts, &state.plan_rows);
        self.accounts = updated_accounts;
        self.persist_accounts();

        let mut migrated_fcm = false;
        if let Some(inspection) = &state.inspection {
            if !inspection.persistent_ids.is_empty() {
                let merged_pids =
                    union_persistent_ids(&self.storage.load_persistent_ids(), &inspection.persistent_ids);
                let _ = self.storage.save_persistent_ids(&merged_pids);
            }
            if state.migrate_fcm {
                if let Some(creds) = inspection.fcm_credentials.clone() {
                    if self.storage.save_fcm_credentials(&creds).is_ok() {
                        self.fcm.reload_credentials(Some(creds));
                        migrated_fcm = true;
                    }
                }
            }
        }

        // If we didn't adopt Python's FCM device identity, register push on THIS device's FCM token
        if !migrated_fcm && !summary.push_refresh_indices.is_empty() {
            self.register_push_for_indices(summary.push_refresh_indices.clone(), window, cx);
        }

        self.modal = None;
        self.show_toast(summary.toast_message(), cx);
        cx.notify();
    }

    pub fn submit_share_code_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.share_code_input.read(cx).value().to_string();
        match import_account(&raw) {
            Err(err) => {
                if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
                    state.status_error = Some(err.to_string());
                }
                cx.notify();
            }
            Ok(acct) => {
                let plan = plan_import(&self.accounts, &[acct]);
                // If it's a PUUID conflict, switch into the Legacy diff preview so the user explicitly chooses!
                if plan.iter().any(|r| {
                    matches!(
                        r.kind,
                        crate::core::legacy_import::ImportMatchKind::PuuidConflict { .. }
                    )
                }) {
                    if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
                        state.tab = ImportTab::Legacy;
                        state.source_path = Some(PathBuf::from("Share Code (Conflict)"));
                        state.inspection = None;
                        state.legacy_error = None;
                        state.plan_rows = plan;
                        state.migrate_fcm = false;
                    }
                    cx.notify();
                    return;
                }

                let (updated, summary) = apply_import_plan(&self.accounts, &plan);
                self.accounts = updated;
                self.persist_accounts();
                if !summary.push_refresh_indices.is_empty() {
                    self.register_push_for_indices(summary.push_refresh_indices.clone(), window, cx);
                }
                self.modal = None;
                self.show_toast(summary.toast_message(), cx);
                cx.notify();
            }
        }
    }

    pub fn submit_manual_seed_import(&mut self, cx: &mut Context<Self>) {
        let name_raw = self.manual_name_input.read(cx).value().trim().to_string();
        let seed_raw = self.manual_seed_input.read(cx).value().trim().to_string();

        let Some(extracted) = extract_seed(&seed_raw) else {
            if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
                state.status_error = Some("Enter a Base32 TOTP secret or otpauth:// URI.".to_string());
            }
            cx.notify();
            return;
        };

        if let Err(err) = decode_seed(&extracted) {
            if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
                state.status_error = Some(err.to_string());
            }
            cx.notify();
            return;
        }

        let name = if name_raw.is_empty() {
            "Manual Account".to_string()
        } else {
            name_raw
        };
        let acct = Account::new(name, normalize_seed(&extracted));
        let plan = plan_import(&self.accounts, &[acct]);
        let (updated, summary) = apply_import_plan(&self.accounts, &plan);
        self.accounts = updated;
        self.persist_accounts();
        self.modal = None;
        self.show_toast(summary.toast_message(), cx);
        cx.notify();
    }

    fn register_push_for_indices(
        &mut self,
        indices: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let work_items: Vec<(usize, Account)> = indices
            .into_iter()
            .filter_map(|i| self.accounts.get(i).cloned().map(|a| (i, a)))
            .collect();
        if work_items.is_empty() {
            return;
        }

        let api = self.api.clone();
        let fcm = self.fcm.clone();
        let rt = self.runtime.clone();

        cx.spawn_in(window, async move |this, cx| {
            let results = rt
                .spawn(async move {
                    let Some(fcm_token) = fcm.wait_for_token(Duration::from_secs(30)).await else {
                        return Vec::new();
                    };
                    let mut updates = Vec::new();
                    for (idx, mut acct) in work_items {
                        let mut token = None;
                        if let Some(ref mut sso) = acct.sso {
                            if let Ok(Some(fresh)) = api.mint_access_token(sso).await {
                                acct.access_token = Some(fresh.clone());
                                token = Some(fresh);
                            }
                        }
                        if token.is_none() {
                            if let Some(cached) = acct.access_token.as_deref() {
                                if is_valid_jwt(cached) {
                                    token = Some(cached.to_string());
                                }
                            }
                        }
                        if let Some(tok) = token {
                            let _ = api.register_mfa_push_device(&tok, &fcm_token).await;
                            updates.push((idx, acct.sso, acct.access_token));
                        }
                    }
                    updates
                })
                .await
                .unwrap_or_default();

            if !results.is_empty() {
                let _ = this.update(cx, |view, cx| {
                    for (idx, new_sso, new_tok) in results {
                        if let Some(slot) = view.accounts.get_mut(idx) {
                            if new_sso.is_some() {
                                slot.sso = new_sso;
                            }
                            if new_tok.is_some() {
                                slot.access_token = new_tok;
                            }
                        }
                    }
                    view.persist_accounts();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // Card Menu & Modal Helpers
    // -------------------------------------------------------------------------

    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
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

    pub fn confirm_remove_account(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.accounts.len() {
            let removed = self.accounts.remove(index);
            let norm = removed.normalized_seed();
            self.pinned_code_seeds.remove(&norm);
            self.persist_accounts();
            self.modal = None;
            self.show_toast(format!("Removed {}", removed.name), cx);
        } else {
            self.modal = None;
        }
        cx.notify();
    }

    // -------------------------------------------------------------------------
    // Settings & Windows Auto-Start
    // -------------------------------------------------------------------------

    pub fn vault_dir_display(&self) -> String {
        self.storage.base_dir().display().to_string()
    }

    pub fn open_settings_modal(&mut self, cx: &mut Context<Self>) {
        self.open_menu_seed = None;
        self.modal = Some(ActiveModal::Settings {
            autostart: is_autostart_enabled(),
            auto_remember: self.settings.auto_tick_rememberme,
            checking_update: false,
            registering_all_push: false,
        });
        cx.notify();
    }

    // -------------------------------------------------------------------------
    // Push Repair: Re-register Single, Bulk Re-register All, Refresh Session (Login)
    // -------------------------------------------------------------------------

    pub fn reregister_push_single(
        &mut self,
        account_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(account) = self.accounts.get(account_idx).cloned() else {
            return;
        };
        if !account.has_sso() && account.access_token.is_none() {
            self.modal = Some(ActiveModal::Notice {
                title: "Login Session Needed".to_string(),
                message: format!(
                    "{} has no saved Riot login session (TOTP-only).\n\nOpen ⋮ → \"Refresh Session (Login)\" to sign in and enable push approvals without disabling 2FA.",
                    account.name
                ),
                is_warning: true,
            });
            cx.notify();
            return;
        }

        self.show_toast(format!("Re-registering push for {}…", account.name), cx);
        let api = self.api.clone();
        let fcm = self.fcm.clone();
        let rt = self.runtime.clone();

        cx.spawn_in(window, async move |this, cx| {
            let res = rt
                .spawn(async move {
                    let Some(fcm_tok) = fcm.wait_for_token(Duration::from_secs(20)).await else {
                        return SinglePushResult::FcmNotReady;
                    };
                    let mut acct = account;
                    let mut token = None;
                    let mut rotated = false;

                    if let Some(ref mut sso) = acct.sso {
                        if sso.get("ssid").is_some_and(|v| !v.is_empty()) {
                            match api.mint_access_token(sso).await {
                                Ok(Some(fresh)) => {
                                    token = Some(fresh);
                                    rotated = true;
                                }
                                Ok(None) => {}
                                Err(err) => {
                                    tracing::warn!("mint_access_token error during push repair: {err}");
                                }
                            }
                        }
                    }
                    if token.is_none() {
                        if let Some(cached) = acct.access_token.as_deref() {
                            if is_valid_jwt(cached) {
                                token = Some(cached.to_string());
                            }
                        }
                    }

                    let Some(tok) = token else {
                        return SinglePushResult::SessionExpired;
                    };

                    match api.register_mfa_push_device(&tok, &fcm_tok).await {
                        Ok(()) => SinglePushResult::Ok {
                            rotated_sso: rotated.then_some(acct.sso).flatten(),
                            access_token: tok,
                        },
                        Err(err) => SinglePushResult::ApiFailed(err),
                    }
                })
                .await;

            let _ = this.update(cx, |view, cx| match res {
                Ok(SinglePushResult::Ok {
                    rotated_sso,
                    access_token,
                }) => {
                    let name = view
                        .accounts
                        .get_mut(account_idx)
                        .map(|slot| {
                            if let Some(new_sso) = rotated_sso {
                                slot.sso = Some(new_sso);
                            }
                            slot.access_token = Some(access_token);
                            slot.name.clone()
                        })
                        .unwrap_or_else(|| "account".to_string());
                    view.persist_accounts();
                    view.show_toast(format!("Push active for {name} ✓"), cx);
                    cx.notify();
                }
                Ok(SinglePushResult::SessionExpired) => {
                    let name = view
                        .accounts
                        .get(account_idx)
                        .map(|a| a.name.clone())
                        .unwrap_or_else(|| "this account".to_string());
                    view.modal = Some(ActiveModal::Notice {
                        title: "Session Expired".to_string(),
                        message: format!(
                            "The saved Riot session for {name} has expired.\n\nClick ⋮ → \"Refresh Session (Login)\" on that card to sign back in and re-enable push notifications (no need to disable 2FA)."
                        ),
                        is_warning: true,
                    });
                    cx.notify();
                }
                Ok(SinglePushResult::FcmNotReady) => {
                    view.modal = Some(ActiveModal::Notice {
                        title: "Push Listener Not Ready".to_string(),
                        message: "The background push listener hasn't acquired an FCM token yet. Wait for the green \"Push\" indicator in the titlebar and try again.".to_string(),
                        is_warning: true,
                    });
                    cx.notify();
                }
                Ok(SinglePushResult::ApiFailed(err)) => {
                    view.modal = Some(ActiveModal::Error {
                        title: "Push Registration Failed".to_string(),
                        message: err.to_string(),
                        details: describe_error(&err),
                        expanded: false,
                        copied: false,
                    });
                    cx.notify();
                }
                Err(e) => {
                    view.modal = Some(ActiveModal::Error {
                        title: "Push Registration Failed".to_string(),
                        message: e.to_string(),
                        details: String::new(),
                        expanded: false,
                        copied: false,
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn reregister_push_all_accounts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ActiveModal::Settings {
            registering_all_push,
            ..
        }) = self.modal.as_mut()
        {
            if *registering_all_push {
                return;
            }
            *registering_all_push = true;
            cx.notify();
        }

        let accounts_snapshot: Vec<(usize, Account)> =
            self.accounts.iter().cloned().enumerate().collect();
        let api = self.api.clone();
        let fcm = self.fcm.clone();
        let rt = self.runtime.clone();

        cx.spawn_in(window, async move |this, cx| {
            let summary = rt
                .spawn(async move {
                    let Some(fcm_tok) = fcm.wait_for_token(Duration::from_secs(20)).await else {
                        return Err("Push listener is not ready yet. Wait for the green \"Push\" indicator and retry.".to_string());
                    };
                    let mut ok_names = Vec::new();
                    let mut expired_names = Vec::new();
                    let mut totp_only_names = Vec::new();
                    let mut failed_names = Vec::new();
                    let mut updates = Vec::new();

                    for (idx, mut acct) in accounts_snapshot {
                        if !acct.has_sso() && acct.access_token.is_none() {
                            totp_only_names.push(acct.name);
                            continue;
                        }
                        let mut token = None;
                        let mut rotated = false;
                        if let Some(ref mut sso) = acct.sso {
                            if sso.get("ssid").is_some_and(|v| !v.is_empty()) {
                                if let Ok(Some(fresh)) = api.mint_access_token(sso).await {
                                    token = Some(fresh);
                                    rotated = true;
                                }
                            }
                        }
                        if token.is_none() {
                            if let Some(cached) = acct.access_token.as_deref() {
                                if is_valid_jwt(cached) {
                                    token = Some(cached.to_string());
                                }
                            }
                        }
                        let Some(tok) = token else {
                            expired_names.push(acct.name);
                            continue;
                        };
                        match api.register_mfa_push_device(&tok, &fcm_tok).await {
                            Ok(()) => {
                                ok_names.push(acct.name);
                                updates.push((
                                    idx,
                                    rotated.then_some(acct.sso).flatten(),
                                    tok,
                                ));
                            }
                            Err(err) => {
                                failed_names.push(format!("{} ({err})", acct.name));
                            }
                        }
                    }

                    Ok(BulkPushSummary {
                        ok_names,
                        expired_names,
                        totp_only_names,
                        failed_names,
                        updates,
                    })
                })
                .await;

            let _ = this.update(cx, |view, cx| match summary {
                Ok(Ok(res)) => {
                    for (idx, new_sso, new_tok) in res.updates {
                        if let Some(slot) = view.accounts.get_mut(idx) {
                            if let Some(sso) = new_sso {
                                slot.sso = Some(sso);
                            }
                            slot.access_token = Some(new_tok);
                        }
                    }
                    view.persist_accounts();

                    let mut lines = vec![format!(
                        "Push registered: {} account(s)",
                        res.ok_names.len()
                    )];
                    if !res.expired_names.is_empty() {
                        lines.push(format!(
                            "\nExpired session (use ⋮ → Refresh Session):\n• {}",
                            res.expired_names.join("\n• ")
                        ));
                    }
                    if !res.totp_only_names.is_empty() {
                        lines.push(format!(
                            "\nNo login session / TOTP-only (use ⋮ → Refresh Session):\n• {}",
                            res.totp_only_names.join("\n• ")
                        ));
                    }
                    if !res.failed_names.is_empty() {
                        lines.push(format!(
                            "\nFailed:\n• {}",
                            res.failed_names.join("\n• ")
                        ));
                    }

                    let has_issues = !res.expired_names.is_empty()
                        || !res.totp_only_names.is_empty()
                        || !res.failed_names.is_empty();
                    view.modal = Some(ActiveModal::Notice {
                        title: "Push Repair Summary".to_string(),
                        message: lines.join("\n"),
                        is_warning: has_issues,
                    });
                    cx.notify();
                }
                Ok(Err(msg)) => {
                    view.modal = Some(ActiveModal::Notice {
                        title: "Push Listener Not Ready".to_string(),
                        message: msg,
                        is_warning: true,
                    });
                    cx.notify();
                }
                Err(e) => {
                    view.modal = Some(ActiveModal::Error {
                        title: "Push Repair Failed".to_string(),
                        message: e.to_string(),
                        details: String::new(),
                        expanded: false,
                        copied: false,
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Re-authenticates an existing account in the browser to refresh its `puuid` + `sso`
    /// and register push notifications WITHOUT calling `enable_mfa` or touching its 2FA seed.
    pub fn refresh_session_via_login(
        &mut self,
        account_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.login_busy {
            return;
        }
        let Some(target) = self.accounts.get(account_idx).cloned() else {
            return;
        };
        self.login_busy = true;
        self.open_menu_seed = None;
        self.show_toast(
            format!("Sign into {} in the browser to refresh push & QR", target.name),
            cx,
        );

        let api = self.api.clone();
        let fcm = self.fcm.clone();
        let rt = self.runtime.clone();
        let custom_browser = self.settings.custom_browser_path.clone();
        let auto_remember = self.settings.auto_tick_rememberme;
        let expected_puuid = target.puuid.clone();
        let target_name = target.name.clone();
        let cancel = Arc::new(AtomicBool::new(false));

        cx.spawn_in(window, async move |this, cx| {
            let outcome = rt
                .spawn(async move {
                    run_session_refresh_pipeline(
                        api,
                        fcm,
                        custom_browser,
                        auto_remember,
                        expected_puuid,
                        target_name,
                        cancel,
                    )
                    .await
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                view.login_busy = false;
                match outcome {
                    Ok(RefreshSessionOutcome::Cancelled) => cx.notify(),
                    Ok(RefreshSessionOutcome::AccountMismatch {
                        expected,
                        signed_in,
                    }) => {
                        view.modal = Some(ActiveModal::Notice {
                            title: "Different Account Signed In".to_string(),
                            message: format!(
                                "You signed into {signed_in}, which does not match {expected}. Your saved account was left untouched."
                            ),
                            is_warning: true,
                        });
                        cx.notify();
                    }
                    Ok(RefreshSessionOutcome::Error {
                        title,
                        message,
                        details,
                    }) => {
                        view.modal = Some(ActiveModal::Error {
                            title,
                            message,
                            details,
                            expanded: false,
                            copied: false,
                        });
                        cx.notify();
                    }
                    Ok(RefreshSessionOutcome::Success {
                        riot_id,
                        puuid,
                        sso,
                        sso_expires,
                        access_token,
                        push_note,
                    }) => {
                        let short_session = sso_expires.is_none();
                        if let Some(slot) = view.accounts.get_mut(account_idx) {
                            if Account::is_generic_name(&slot.name)
                                && !Account::is_generic_name(&riot_id)
                            {
                                slot.name = riot_id.clone();
                            }
                            if puuid.is_some() {
                                slot.puuid = puuid;
                            }
                            slot.sso = Some(sso);
                            slot.sso_expires = sso_expires;
                            slot.access_token = access_token;
                            let display_name = slot.name.clone();
                            view.persist_accounts();

                            let mut msg = format!(
                                "Session refreshed for {display_name} (2FA seed preserved){push_note}"
                            );
                            if short_session {
                                msg.push_str("\n\nNote: Riot gave a short session (\"Stay signed in\" was off). Push & QR may stop working in a few days unless ticked.");
                            }
                            view.modal = Some(ActiveModal::Notice {
                                title: "Session Refreshed".to_string(),
                                message: msg,
                                is_warning: short_session,
                            });
                        }
                        cx.notify();
                    }
                    Err(e) => {
                        view.modal = Some(ActiveModal::Error {
                            title: "Session Refresh Failed".to_string(),
                            message: e.to_string(),
                            details: String::new(),
                            expanded: false,
                            copied: false,
                        });
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn toggle_autostart(&mut self, cx: &mut Context<Self>) {
        let next = !is_autostart_enabled();
        match set_autostart_enabled(next) {
            Ok(()) => {
                if let Some(ActiveModal::Settings { autostart, .. }) = self.modal.as_mut() {
                    *autostart = next;
                }
                if let Some(tray) = cx
                    .try_global::<GlobalTray>()
                    .and_then(|g| g.0.clone())
                {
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

    pub fn toggle_auto_rememberme(&mut self, cx: &mut Context<Self>) {
        self.settings.auto_tick_rememberme = !self.settings.auto_tick_rememberme;
        let _ = self.storage.save_settings(&self.settings);
        if let Some(ActiveModal::Settings { auto_remember, .. }) = self.modal.as_mut() {
            *auto_remember = self.settings.auto_tick_rememberme;
        }
        cx.notify();
    }

    pub fn open_vault_folder(&self) {
        let _ = std::fs::create_dir_all(self.storage.base_dir());
        let _ = open::that(self.storage.base_dir());
    }

    pub fn manual_check_for_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ActiveModal::Settings {
            checking_update, ..
        }) = self.modal.as_mut()
        {
            if *checking_update {
                return;
            }
            *checking_update = true;
            cx.notify();
        }
        let rt = self.runtime.clone();
        cx.spawn_in(window, async move |this, cx| {
            let maybe_info = rt
                .spawn(async move { check_for_update().await })
                .await
                .ok()
                .flatten();
            let _ = this.update(cx, |view, cx| {
                if let Some(info) = maybe_info {
                    view.modal = Some(ActiveModal::Update(UpdateModalState {
                        info,
                        downloading: false,
                        done_bytes: 0,
                        total_bytes: 0,
                        cancel_flag: Arc::new(AtomicBool::new(false)),
                    }));
                } else {
                    if let Some(ActiveModal::Settings {
                        checking_update, ..
                    }) = view.modal.as_mut()
                    {
                        *checking_update = false;
                    }
                    view.show_toast("You're on the latest version", cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // Auto-Updater Actions
    // -------------------------------------------------------------------------

    pub fn cancel_or_close_update(&mut self, cx: &mut Context<Self>) {
        if let Some(ActiveModal::Update(state)) = self.modal.as_ref() {
            state.cancel_flag.store(true, Ordering::Relaxed);
        }
        self.modal = None;
        cx.notify();
    }

    pub fn begin_update_download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ActiveModal::Update(state)) = self.modal.as_mut() else {
            return;
        };
        if state.info.asset_url.is_none() {
            let _ = open::that(&state.info.url);
            self.modal = None;
            cx.notify();
            return;
        }

        state.downloading = true;
        state.cancel_flag.store(false, Ordering::Relaxed);
        let info = state.info.clone();
        let cancel = state.cancel_flag.clone();
        cx.notify();

        let (prog_tx, prog_rx) = async_channel::unbounded::<(u64, u64)>();
        let rt = self.runtime.clone();

        // Progress UI bridge
        cx.spawn_in(window, async move |this, cx| {
            while let Ok((done, total)) = prog_rx.recv().await {
                let res = this.update(cx, |view, cx| {
                    if let Some(ActiveModal::Update(st)) = view.modal.as_mut() {
                        st.done_bytes = done;
                        st.total_bytes = total;
                        cx.notify();
                    }
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();

        cx.spawn_in(window, async move |this, cx| {
            let res = rt
                .spawn(async move {
                    let exe = std::env::current_exe()?;
                    let mut last_pct: i32 = -1;
                    download_update(&info, &exe, cancel, |done, total| {
                        let pct = if total > 0 {
                            ((done * 100) / total) as i32
                        } else {
                            -1
                        };
                        if pct != last_pct || total == 0 {
                            last_pct = pct;
                            let _ = prog_tx.try_send((done, total));
                        }
                    })
                    .await
                })
                .await;

            let _ = this.update(cx, |view, cx| match res {
                Ok(Ok(new_path)) => {
                    if let Err(err) = launch_swap(&new_path) {
                        view.modal = Some(ActiveModal::Error {
                            title: "Update Failed".to_string(),
                            message: "Could not start the update swap.".to_string(),
                            details: describe_error(&err),
                            expanded: false,
                            copied: false,
                        });
                        cx.notify();
                    } else {
                        view.fcm.stop();
                        cx.quit();
                    }
                }
                Ok(Err(err)) => {
                    if !err.to_string().contains("cancelled") {
                        view.modal = Some(ActiveModal::Error {
                            title: "Update Failed".to_string(),
                            message: "The update could not be downloaded.".to_string(),
                            details: describe_error(&err),
                            expanded: false,
                            copied: false,
                        });
                    }
                    cx.notify();
                }
                Err(e) => {
                    view.modal = Some(ActiveModal::Error {
                        title: "Update Failed".to_string(),
                        message: e.to_string(),
                        details: String::new(),
                        expanded: false,
                        copied: false,
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Render for MainWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (push_label, push_color) = match self.fcm_status {
            FcmStatus::Connected => ("Push", theme::success()),
            FcmStatus::Connecting | FcmStatus::Reconnecting => ("Syncing", theme::accent()),
            FcmStatus::Offline => ("Offline", theme::muted()),
        };

        let q_lower = self.filter_query.trim().to_ascii_lowercase();
        let filtered: Vec<(usize, Account, String)> = self
            .accounts
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                q_lower.is_empty() || a.name.to_ascii_lowercase().contains(&q_lower)
            })
            .map(|(i, a)| {
                let code = self
                    .cached_codes
                    .get(i)
                    .cloned()
                    .unwrap_or_else(|| "------".to_string());
                (i, a.clone(), code)
            })
            .collect();

        let rem_frac = self.remaining_frac;
        let rem_secs = self.remaining_secs;
        let has_filtered = !filtered.is_empty();
        let card_elements: Vec<_> = filtered
            .into_iter()
            .map(|(orig_idx, acc, raw_code)| {
                self.render_account_card(orig_idx, acc, raw_code, rem_frac, rem_secs, cx)
                    .into_any_element()
            })
            .collect();

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::win_bg())
            .border_1()
            .border_color(theme::border_strong())
            .text_color(theme::text())
            // Clicking anywhere outside an open card menu dismisses it
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.open_menu_seed.is_some() {
                        this.open_menu_seed = None;
                        cx.notify();
                    }
                }),
            )
            // 1. Custom Frameless Draggable Titlebar (36px)
            // Note: WindowControlArea::Drag MUST only cover the left drag strip, NOT the
            // minimize/close buttons, otherwise Windows WM_NCHITTEST treats button clicks as drags.
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(36.0))
                    .bg(theme::title_bg())
                    .border_b_1()
                    .border_color(theme::border())
                    .flex_none()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .h_full()
                            .pl(px(12.0))
                            .items_center()
                            .gap(px(8.0))
                            .window_control_area(WindowControlArea::Drag)
                            .child(
                                div()
                                    .w(px(18.0))
                                    .h(px(18.0))
                                    .rounded(px(5.0))
                                    .bg(theme::btn_primary_bg())
                                    .border_1()
                                    .border_color(theme::btn_primary_border())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(10.0))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(theme::accent())
                                    .child("R"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::subtext())
                                    .child("RIOTMOBILE-2FA-RS"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(5.0))
                                    .bg(theme::card_bg())
                                    .border_1()
                                    .border_color(theme::border())
                                    .child(
                                        div()
                                            .w(px(6.0))
                                            .h(px(6.0))
                                            .rounded_full()
                                            .bg(push_color),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(push_color)
                                            .child(push_label),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h_full()
                            .pr(px(8.0))
                            .gap(px(4.0))
                            .flex_none()
                            .child(
                                div()
                                    .id("title-min")
                                    .w(px(26.0))
                                    .h(px(24.0))
                                    .rounded(px(5.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(theme::muted())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::card_hover()).text_color(theme::text()))
                                    .on_click(|_, window, _| {
                                        window.minimize_window();
                                    })
                                    .child("—"),
                            )
                            .child(
                                div()
                                    .id("title-close")
                                    .w(px(26.0))
                                    .h(px(24.0))
                                    .rounded(px(5.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(theme::muted())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::danger_bg()).text_color(theme::danger()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.hide_to_tray(window, cx);
                                    }))
                                    .child("✕"),
                            ),
                    ),
            )
            // 2. Pinned Quick Filter + "+ Add" Row
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(12.0))
                    .pt(px(10.0))
                    .pb(px(8.0))
                    .flex_none()
                    .child(div().flex_1().min_w_0().child(self.filter_input.clone()))
                    .child(
                        div()
                            .id("btn-add-account")
                            .h(px(32.0))
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .bg(theme::btn_primary_bg())
                            .border_1()
                            .border_color(theme::btn_primary_border())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::btn_primary_text())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::btn_primary_hover()))
                            .flex_none()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start_add_via_login(window, cx);
                            }))
                            .child(if self.login_busy { "Signing in…" } else { "+ Add" }),
                    ),
            )
            // Optional First-Run Python Auto-Detect Banner
            .when_some(self.legacy_banner_count, |el, count| {
                el.child(
                    div()
                        .mx(px(12.0))
                        .mb(px(8.0))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(theme::btn_primary_bg())
                        .border_1()
                        .border_color(theme::btn_primary_border())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .flex_none()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(theme::btn_primary_text())
                                .child(format!(
                                    "Found {count} account(s) in Riot2FA (Python)"
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .id("banner-import-now")
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded(px(5.0))
                                        .bg(theme::accent())
                                        .text_size(px(11.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::win_bg())
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_import_modal(ImportTab::Legacy, window, cx);
                                        }))
                                        .child("Import"),
                                )
                                .child(
                                    div()
                                        .id("banner-dismiss")
                                        .px(px(4.0))
                                        .text_xs()
                                        .text_color(theme::subtext())
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.legacy_banner_count = None;
                                            this.settings.legacy_import_dismissed = true;
                                            let _ = this.storage.save_settings(&this.settings);
                                            cx.notify();
                                        }))
                                        .child("✕"),
                                ),
                        ),
                )
            })
            // 3. Vertically Scrollable Account Card Stack + Visible Slim Scrollbar
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .pl(px(12.0))
                    .pr(px(4.0))
                    .pb(px(10.0))
                    .gap(px(4.0))
                    .child(
                        div()
                            .id("accounts-scroll")
                            .track_scroll(&self.scroll_state.handle)
                            .on_scroll(|_, window, _| {
                                window.refresh();
                            })
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .when(self.accounts.is_empty(), |el| {
                                el.child(
                                    div()
                                        .py(px(90.0))
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::subtext())
                                                .child("No accounts yet"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::muted())
                                                .child("Click + Add to sign in, or Import below"),
                                        ),
                                )
                            })
                            .when(!self.accounts.is_empty() && !has_filtered, |el| {
                                el.child(
                                    div()
                                        .py(px(80.0))
                                        .flex()
                                        .justify_center()
                                        .text_xs()
                                        .text_color(theme::muted())
                                        .child("No matching accounts"),
                                )
                            })
                            .children(card_elements),
                    )
                    .child(vertical_scrollbar(
                        "accounts-scrollbar",
                        &self.scroll_state,
                    )),
            )
            // 4. Pinned Bottom Dock
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(44.0))
                    .px(px(12.0))
                    .bg(theme::title_bg())
                    .border_t_1()
                    .border_color(theme::border())
                    .flex_none()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("dock-settings")
                                    .w(px(26.0))
                                    .h(px(26.0))
                                    .rounded(px(6.0))
                                    .bg(theme::btn_bg())
                                    .border_1()
                                    .border_color(theme::border_strong())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(theme::subtext())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::btn_hover()).text_color(theme::text()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_settings_modal(cx);
                                    }))
                                    .child("⚙"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::muted())
                                    .child(format!("DPAPI · {}", self.accounts.len())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("dock-import")
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .bg(theme::btn_bg())
                                    .border_1()
                                    .border_color(theme::border_strong())
                                    .text_xs()
                                    .text_color(theme::text())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::btn_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_import_modal(ImportTab::Legacy, window, cx);
                                    }))
                                    .child("Import"),
                            )
                            .child(
                                div()
                                    .id("dock-qr")
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .bg(theme::btn_bg())
                                    .border_1()
                                    .border_color(theme::border_strong())
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::accent())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::btn_hover()).border_color(theme::accent()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.start_qr_scan(None, window, cx);
                                    }))
                                    .child("▣ Scan QR"),
                            ),
                    ),
            )
            // Floating Toast Overlay
            .when_some(self.toast_text.clone(), |el, txt| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(52.0))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px(px(14.0))
                                .py(px(6.0))
                                .rounded(px(8.0))
                                .bg(theme::toast_bg())
                                .border_1()
                                .border_color(theme::toast_border())
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::toast_text())
                                .child(txt),
                        ),
                )
            })
            // In-Window Modal Backdrop & Content
            .when_some(self.modal.clone(), |el, modal| {
                el.child(render_modal_overlay(&modal, self, cx))
            })
    }
}

impl MainWindow {
    fn render_account_card(
        &self,
        orig_idx: usize,
        acc: Account,
        raw_code: String,
        rem_frac: f32,
        rem_secs: u64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let norm_seed = acc.normalized_seed();
        let is_pinned = self.pinned_code_seeds.contains(&norm_seed);
        let is_hovered = self.hovered_code_seed.as_deref() == Some(norm_seed.as_str());
        let is_revealed = is_pinned || is_hovered;
        let menu_open = self.open_menu_seed.as_deref() == Some(norm_seed.as_str());

        let has_push = acc.has_push_capability();
        let has_qr = acc.has_qr_capability();
        let sso_expired = acc.is_sso_known_expired();
        let (badge_text, badge_color) = if sso_expired {
            ("Session expired", theme::warn())
        } else if has_push {
            ("Push · QR", theme::success())
        } else {
            ("TOTP only", theme::muted())
        };

        let formatted_code = format_code_spaced(&raw_code);
        let seed_for_hover = norm_seed.clone();
        let seed_for_pin = norm_seed.clone();
        let seed_for_menu = norm_seed.clone();
        let code_for_copy = raw_code.clone();

        let acc_for_view = acc.clone();
        let acc_for_copy_seed = acc.clone();
        let acc_for_share = acc.clone();
        let name_for_remove = acc.name.clone();

        div()
            .relative()
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(10.0))
            .bg(theme::card_bg())
            .border_1()
            .border_color(theme::border())
            .flex()
            .flex_col()
            .gap(px(8.0))
            // Top Row: Account Name + Capability + Direct QR Button + ⋮ Menu
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .truncate()
                                    .child(acc.name.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .mt(px(2.0))
                                    .child(
                                        div()
                                            .w(px(6.0))
                                            .h(px(6.0))
                                            .rounded_full()
                                            .bg(badge_color),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(badge_color)
                                            .child(badge_text),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .flex_none()
                            .when(has_qr, |el| {
                                el.child(
                                    div()
                                        .id(("card-qr", orig_idx))
                                        .w(px(26.0))
                                        .h(px(26.0))
                                        .rounded(px(6.0))
                                        .bg(theme::btn_bg())
                                        .border_1()
                                        .border_color(theme::border_strong())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_xs()
                                        .text_color(theme::accent())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::btn_hover()).border_color(theme::accent()))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.start_qr_scan(Some(orig_idx), window, cx);
                                        }))
                                        .child("▣"),
                                )
                            })
                            .child(
                                div()
                                    .id(("card-menu-btn", orig_idx))
                                    .w(px(26.0))
                                    .h(px(26.0))
                                    .rounded(px(6.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_sm()
                                    .text_color(theme::muted())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::card_hover()).text_color(theme::text()))
                                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.open_menu_seed.as_deref()
                                            == Some(seed_for_menu.as_str())
                                        {
                                            this.open_menu_seed = None;
                                        } else {
                                            this.open_menu_seed = Some(seed_for_menu.clone());
                                        }
                                        cx.notify();
                                    }))
                                    .child("⋮"),
                            ),
                    ),
            )
            // Bottom Row: Code Field (hover-only peek + click to pin/hide) | Copy Button + Countdown Ring
            .child(
                div()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(theme::border())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id(("code-field", orig_idx))
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(theme::win_bg())
                            .border_1()
                            .border_color(if is_pinned {
                                theme::accent()
                            } else {
                                theme::border()
                            })
                            .cursor_pointer()
                            .on_hover(cx.listener(move |this, hovered, _, cx| {
                                if *hovered {
                                    this.hovered_code_seed = Some(seed_for_hover.clone());
                                } else if this.hovered_code_seed.as_deref()
                                    == Some(seed_for_hover.as_str())
                                {
                                    this.hovered_code_seed = None;
                                }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.pinned_code_seeds.remove(&seed_for_pin) {
                                    this.pinned_code_seeds.insert(seed_for_pin.clone());
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(20.0))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(if is_revealed {
                                        theme::accent()
                                    } else {
                                        theme::muted()
                                    })
                                    .child(if is_revealed {
                                        formatted_code
                                    } else {
                                        "••• •••".to_string()
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .flex_none()
                            .when(is_pinned, |el| {
                                el.child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .bg(theme::btn_primary_bg())
                                        .text_size(px(10.0))
                                        .text_color(theme::accent())
                                        .child("Shown"),
                                )
                            })
                            .child(
                                div()
                                    .id(("copy-code-btn", orig_idx))
                                    .h(px(28.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(theme::btn_bg())
                                    .border_1()
                                    .border_color(theme::border_strong())
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .text_xs()
                                    .text_color(theme::text())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::btn_hover()).border_color(theme::accent()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if code_for_copy != "ERROR" && code_for_copy != "------" {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                code_for_copy.clone(),
                                            ));
                                            this.show_toast("Copied to clipboard", cx);
                                        }
                                    }))
                                    .child("⧉ Copy"),
                            )
                            .child(countdown_ring(rem_frac, rem_secs)),
                    ),
            )
            // Popover Card Action Menu (deferred so it always paints above sibling cards)
            .when(menu_open, |el| {
                el.child(gpui::deferred(
                    div()
                        .id(("card-menu-pop", orig_idx))
                        .absolute()
                        .right(px(10.0))
                        .top(px(38.0))
                        .w(px(184.0))
                        .py(px(4.0))
                        .rounded(px(8.0))
                        .bg(theme::title_bg())
                        .border_1()
                        .border_color(theme::border_strong())
                        .flex()
                        .flex_col()
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(menu_item(
                            ("m-rereg-push", orig_idx),
                            "Re-register Push",
                            theme::accent(),
                            cx.listener(move |this, _, window, cx| {
                                this.open_menu_seed = None;
                                this.reregister_push_single(orig_idx, window, cx);
                            }),
                        ))
                        .child(menu_item(
                            ("m-refresh-login", orig_idx),
                            "Refresh Session (Login)",
                            theme::text(),
                            cx.listener(move |this, _, window, cx| {
                                this.open_menu_seed = None;
                                this.refresh_session_via_login(orig_idx, window, cx);
                            }),
                        ))
                        .child(div().my(px(4.0)).h(px(1.0)).bg(theme::border()))
                        .child(menu_item(
                            ("m-view", orig_idx),
                            "View Seed",
                            theme::text(),
                            cx.listener(move |this, _, _, cx| {
                                this.open_menu_seed = None;
                                this.modal = Some(ActiveModal::ViewSeed {
                                    name: acc_for_view.name.clone(),
                                    seed: acc_for_view.seed.clone(),
                                    copied: false,
                                });
                                cx.notify();
                            }),
                        ))
                        .child(menu_item(
                            ("m-copy-seed", orig_idx),
                            "Copy Seed",
                            theme::text(),
                            cx.listener(move |this, _, _, cx| {
                                this.open_menu_seed = None;
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    acc_for_copy_seed.seed.clone(),
                                ));
                                this.show_toast("Copied Base32 seed", cx);
                            }),
                        ))
                        .child(menu_item(
                            ("m-share", orig_idx),
                            "Share Account",
                            theme::text(),
                            cx.listener(move |this, _, _, cx| {
                                this.open_menu_seed = None;
                                match export_account(&acc_for_share) {
                                    Ok(code) => {
                                        this.modal = Some(ActiveModal::Share {
                                            name: acc_for_share.name.clone(),
                                            code,
                                            copied: false,
                                        });
                                    }
                                    Err(err) => {
                                        this.modal = Some(ActiveModal::Error {
                                            title: "Share Failed".to_string(),
                                            message: err.to_string(),
                                            details: String::new(),
                                            expanded: false,
                                            copied: false,
                                        });
                                    }
                                }
                                cx.notify();
                            }),
                        ))
                        .child(div().my(px(4.0)).h(px(1.0)).bg(theme::border()))
                        .child(menu_item(
                            ("m-remove", orig_idx),
                            "Remove",
                            theme::danger(),
                            cx.listener(move |this, _, _, cx| {
                                this.open_menu_seed = None;
                                this.modal = Some(ActiveModal::RemoveConfirm {
                                    index: orig_idx,
                                    name: name_for_remove.clone(),
                                });
                                cx.notify();
                            }),
                        )),
                ))
            })
    }
}

fn menu_item(
    id: (&'static str, usize),
    label: &'static str,
    color: gpui::Rgba,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(12.0))
        .py(px(6.0))
        .text_xs()
        .text_color(color)
        .cursor_pointer()
        .hover(|s| s.bg(theme::card_hover()))
        .on_click(on_click)
        .child(label)
}

fn compute_codes(accounts: &[Account]) -> Vec<String> {
    accounts
        .iter()
        .map(|a| get_code(&a.seed).unwrap_or_else(|_| "ERROR".to_string()))
        .collect()
}

enum SinglePushResult {
    Ok {
        rotated_sso: Option<HashMap<String, String>>,
        access_token: String,
    },
    SessionExpired,
    FcmNotReady,
    ApiFailed(anyhow::Error),
}

struct BulkPushSummary {
    ok_names: Vec<String>,
    expired_names: Vec<String>,
    totp_only_names: Vec<String>,
    failed_names: Vec<String>,
    updates: Vec<(usize, Option<HashMap<String, String>>, String)>,
}

enum RefreshSessionOutcome {
    Cancelled,
    AccountMismatch {
        expected: String,
        signed_in: String,
    },
    Error {
        title: String,
        message: String,
        details: String,
    },
    Success {
        riot_id: String,
        puuid: Option<String>,
        sso: HashMap<String, String>,
        sso_expires: Option<i64>,
        access_token: Option<String>,
        push_note: String,
    },
}

async fn run_session_refresh_pipeline(
    api: RiotApiClient,
    fcm: FcmServiceHandle,
    custom_browser: Option<String>,
    auto_remember: bool,
    expected_puuid: Option<String>,
    target_name: String,
    cancel: Arc<AtomicBool>,
) -> RefreshSessionOutcome {
    let session = match capture_riot_login(
        custom_browser.as_deref(),
        auto_remember,
        cancel,
        Duration::from_secs(600),
    )
    .await
    {
        Ok(Some(s)) => s,
        Ok(None) => return RefreshSessionOutcome::Cancelled,
        Err(err) => {
            return RefreshSessionOutcome::Error {
                title: "Session Refresh Failed".to_string(),
                message: err.to_string(),
                details: describe_error(&err),
            };
        }
    };

    if session.cookies.is_empty() {
        return RefreshSessionOutcome::Error {
            title: "Session Refresh Error".to_string(),
            message: "Login succeeded, but session cookies could not be captured.".to_string(),
            details: String::new(),
        };
    }

    let csrf = match api.fetch_new_csrf_token(&session.cookies).await {
        Ok(c) => c,
        Err(_) => match session.csrf {
            Some(c) if !c.is_empty() => c,
            _ => {
                return RefreshSessionOutcome::Error {
                    title: "CSRF Error".to_string(),
                    message: "Login succeeded, but the CSRF token could not be read.".to_string(),
                    details: String::new(),
                };
            }
        },
    };

    let (riot_id, puuid) = match api.fetch_account_user(&session.cookies, &csrf).await {
        Ok(user) => (riot_id_from_user(&user), puuid_from_user(&user)),
        Err(_) => (target_name.clone(), expected_puuid.clone()),
    };

    // Guard against accidentally signing into a different Riot account
    if let (Some(exp), Some(got)) = (expected_puuid.as_deref(), puuid.as_deref()) {
        if !exp.is_empty() && !got.is_empty() && exp != got {
            return RefreshSessionOutcome::AccountMismatch {
                expected: target_name,
                signed_in: riot_id,
            };
        }
    }

    let mut sso = session.sso;
    let mut access_token = None;
    if sso.get("ssid").is_some_and(|v| !v.is_empty()) {
        if let Ok(Some(tok)) = api.mint_access_token(&mut sso).await {
            access_token = Some(tok);
        }
    }

    let push_note = match (&puuid, &access_token) {
        (None, _) => "\n\n(Push approval unavailable: could not read account PUUID.)".to_string(),
        (_, None) => "\n\n(Push approval unavailable: missing RSO access token.)".to_string(),
        (Some(_), Some(tok)) => match fcm.wait_for_token(Duration::from_secs(30)).await {
            Some(fcm_tok) => match api.register_mfa_push_device(tok, &fcm_tok).await {
                Ok(()) => "\n\nPush approval is now active on this PC.".to_string(),
                Err(err) => format!("\n\n(Push approval registration failed: {err})"),
            },
            None => "\n\n(Push approval unavailable: push listener not ready yet.)".to_string(),
        },
    };

    RefreshSessionOutcome::Success {
        riot_id,
        puuid,
        sso,
        sso_expires: session.sso_expires,
        access_token,
        push_note,
    }
}

enum LoginOutcome {
    Cancelled,
    EmailMfaRequired,
    Error {
        title: String,
        message: String,
        details: String,
    },
    Success {
        account: Account,
        warn: Option<String>,
        push_note: String,
    },
}

enum QrFetchResult {
    SessionExpired,
    Ready {
        access_token: String,
        rotated_sso: Option<HashMap<String, String>>,
        location_text: String,
        maps_url: Option<String>,
        time_text: Option<String>,
    },
}

async fn run_riot_login_pipeline(
    api: RiotApiClient,
    fcm: FcmServiceHandle,
    custom_browser: Option<String>,
    auto_remember: bool,
    cancel: Arc<AtomicBool>,
) -> LoginOutcome {
    let session = match capture_riot_login(
        custom_browser.as_deref(),
        auto_remember,
        cancel,
        Duration::from_secs(600),
    )
    .await
    {
        Ok(Some(s)) => s,
        Ok(None) => return LoginOutcome::Cancelled,
        Err(err) => {
            return LoginOutcome::Error {
                title: "Login Failed".to_string(),
                message: err.to_string(),
                details: describe_error(&err),
            };
        }
    };

    if session.cookies.is_empty() {
        return LoginOutcome::Error {
            title: "Login Error".to_string(),
            message: "Login succeeded, but account session cookies could not be captured."
                .to_string(),
            details: String::new(),
        };
    }

    let csrf = match api.fetch_new_csrf_token(&session.cookies).await {
        Ok(c) => c,
        Err(_) => match session.csrf {
            Some(c) if !c.is_empty() => c,
            _ => {
                return LoginOutcome::Error {
                    title: "CSRF Error".to_string(),
                    message: "Login succeeded, but the CSRF token could not be read.".to_string(),
                    details: String::new(),
                };
            }
        },
    };

    let (name, puuid) = match api.fetch_account_user(&session.cookies, &csrf).await {
        Ok(user) => (riot_id_from_user(&user), puuid_from_user(&user)),
        Err(_) => ("Unknown".to_string(), None),
    };

    if let Ok(factors) = api.fetch_mfa_factors(&session.cookies, &csrf).await {
        if !is_email_mfa_enabled(&factors) {
            return LoginOutcome::EmailMfaRequired;
        }
    }

    let seed = match api.enable_mfa(&session.cookies, &csrf).await {
        Ok(s) => s,
        Err(err) => {
            return LoginOutcome::Error {
                title: "Enable MFA Failed".to_string(),
                message: err.to_string(),
                details: describe_error(&err),
            };
        }
    };

    let mut sso = session.sso;
    let mut access_token = None;
    if sso.get("ssid").is_some_and(|v| !v.is_empty()) {
        if let Ok(Some(tok)) = api.mint_access_token(&mut sso).await {
            access_token = Some(tok);
        }
    }

    let mut warn = None;
    if let Some(ref tok) = access_token {
        if let Err(err) = api.verify_mfa(tok, &seed).await {
            warn = Some(format!(
                "MFA enabled, but verification returned an error: {err} (seed saved anyway)."
            ));
        }
    }

    let push_note = match (&puuid, &access_token) {
        (None, _) => "\n\n(Push approval unavailable: could not read account PUUID.)".to_string(),
        (_, None) => "\n\n(Push approval unavailable: missing RSO access token.)".to_string(),
        (Some(_), Some(tok)) => match fcm.wait_for_token(Duration::from_secs(30)).await {
            Some(fcm_tok) => match api.register_mfa_push_device(tok, &fcm_tok).await {
                Ok(()) => "\n\nPush approval is enabled for this account.".to_string(),
                Err(err) => format!("\n\n(Push approval registration failed: {err})"),
            },
            None => "\n\n(Push approval unavailable: FCM listener not ready yet.)".to_string(),
        },
    };

    let mut account = Account::new(name, seed);
    account.puuid = puuid;
    if !sso.is_empty() {
        account.sso = Some(sso);
        account.sso_expires = session.sso_expires;
    }
    account.access_token = access_token;

    LoginOutcome::Success {
        account,
        warn,
        push_note,
    }
}
