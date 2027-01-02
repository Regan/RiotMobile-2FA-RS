use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;

use gpui::{
    Focusable, KeyDownEvent, Keystroke, Modifiers, PlatformInput, Window, WindowOptions,
    prelude::*, px, size,
};

use super::login::LoginState;
use super::{ActiveModal, ImportTab, MainWindow};
use crate::core::backup;
use crate::core::models::Account;
use crate::core::storage::AppStorage;
use crate::net::fcm::FcmServiceHandle;
use crate::net::riot_api::RiotApiClient;
use crate::ui::main_window::WindowDependencies;
use crate::ui::text_input::TextInput;
use crate::ui::theme;

fn key_down(key: &str, ctrl: bool) -> PlatformInput {
    PlatformInput::KeyDown(KeyDownEvent {
        keystroke: Keystroke {
            modifiers: Modifiers {
                control: ctrl,
                ..Default::default()
            },
            key: key.to_string(),
            key_char: None,
        },
        is_held: false,
        prefer_character_input: false,
    })
}

fn draw(window: &mut Window, cx: &mut gpui::App) {
    window.refresh();
    window.draw(cx).clear(cx);
}

#[test]
#[ignore = "requires a Windows desktop with a graphics device"]
fn enter_key_submits_dialogs_without_reentrant_panic() {
    let dir = tempfile::tempdir().unwrap();
    let storage = AppStorage::from_dir(dir.path().into());
    let mut vault = storage.open_vault().unwrap();
    vault
        .replace(vec![Account::new("Original#NA1", "JBSWY3DPEHPK3PXP")])
        .unwrap();

    // Create a valid encrypted backup file to exercise the unlock passphrase field.
    let backup_path = dir.path().join("sample.r2fabak");
    let raw_backup = backup::export_encrypted_backup(
        &[Account::new("Backup#NA1", "MZXW6YTBOI")],
        "correct-horse-battery",
        false,
    )
    .unwrap();
    std::fs::write(&backup_path, raw_backup).unwrap();

    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (tx, fcm_rx) = async_channel::unbounded();
    let deps = WindowDependencies {
        accounts: vault,
        api: RiotApiClient::new().unwrap(),
        runtime: runtime.handle().clone(),
        fcm: FcmServiceHandle::start(runtime.handle(), storage.clone(), tx),
        storage: storage.clone(),
        fcm_rx,
        cmd_rx: async_channel::unbounded().1,
        window_visible: Arc::new(AtomicBool::new(false)),
    };

    gpui_platform::application().run(move |cx| {
        let open = cx.open_window(
            WindowOptions {
                show: false,
                focus: false,
                ..Default::default()
            },
            move |w, cx| cx.new(|cx| MainWindow::new(deps, w, cx)),
        );
        cx.spawn(async move |cx| {
            let handle = open.await.unwrap();
            let viewport = size(px(theme::MAIN_WIN_W), px(theme::MAIN_WIN_H));
            cx.update_window(handle.into(), |_, w, _| w.resize(viewport))
                .unwrap();

            // 1. Rename modal: Enter commits the renamed account without panicking.
            cx.update_window(handle.into(), |root, w, cx| {
                let view = root.downcast::<MainWindow>().unwrap();
                view.update(cx, |this, cx| {
                    let key = this.accounts.key(0);
                    this.open_rename_modal(key, w, cx);
                    if let Some(ActiveModal::Rename { input, .. }) = &this.modal {
                        input.update(cx, |field, cx| field.set_value("Renamed#NA1", cx));
                    }
                });
                draw(w, cx);
                w.dispatch_event(key_down("enter", false), cx);
                draw(w, cx);
            })
            .unwrap();
            cx.background_executor()
                .timer(Duration::from_millis(20))
                .await;
            cx.update_window(handle.into(), |root, w, cx| {
                draw(w, cx);
                let view = root.downcast::<MainWindow>().unwrap();
                let this = view.read(cx);
                assert!(this.modal.is_none(), "rename modal should close on Enter");
                assert_eq!(this.accounts[0].name, "Renamed#NA1");
            })
            .unwrap();

            // 2. Export passphrase field 1: Enter reaches validation without panicking.
            cx.update_window(handle.into(), |root, w, cx| {
                let view = root.downcast::<MainWindow>().unwrap();
                view.update(cx, |this, cx| this.open_export_modal(w, cx));
                draw(w, cx);
                w.dispatch_event(key_down("enter", false), cx);
                draw(w, cx);
            })
            .unwrap();
            cx.background_executor()
                .timer(Duration::from_millis(20))
                .await;
            cx.update_window(handle.into(), |root, w, cx| {
                draw(w, cx);
                let view = root.downcast::<MainWindow>().unwrap();
                let this = view.read(cx);
                match &this.modal {
                    Some(ActiveModal::Export(st)) => assert!(
                        st.error
                            .as_deref()
                            .is_some_and(|e| e.contains("at least 8 characters")),
                        "unexpected export field 1 error: {:?}",
                        st.error
                    ),
                    _ => panic!("expected export modal"),
                }
            })
            .unwrap();

            // 3. Export confirm passphrase field 2: Enter reaches mismatch validation without panicking.
            cx.update_window(handle.into(), |root, w, cx| {
                let view = root.downcast::<MainWindow>().unwrap();
                view.update(cx, |this, cx| {
                    if let Some(ActiveModal::Export(st)) = &this.modal {
                        st.passphrase_input
                            .update(cx, |f, cx| f.set_value("strong-pass-123", cx));
                        st.confirm_input
                            .update(cx, |f, cx| f.set_value("different-pass", cx));
                        let fh = st.confirm_input.focus_handle(cx);
                        w.focus(&fh, cx);
                    }
                });
                draw(w, cx);
                w.dispatch_event(key_down("enter", false), cx);
                draw(w, cx);
            })
            .unwrap();
            cx.background_executor()
                .timer(Duration::from_millis(20))
                .await;
            cx.update_window(handle.into(), |root, w, cx| {
                draw(w, cx);
                let view = root.downcast::<MainWindow>().unwrap();
                let this = view.read(cx);
                match &this.modal {
                    Some(ActiveModal::Export(st)) => {
                        assert_eq!(st.error.as_deref(), Some("Passphrases do not match."));
                    }
                    _ => panic!("expected export modal"),
                }
            })
            .unwrap();

            // 4. Import encrypted backup unlock passphrase field: Enter triggers validation without panicking.
            let backup_path_clone = backup_path.clone();
            cx.update_window(handle.into(), |root, w, cx| {
                let view = root.downcast::<MainWindow>().unwrap();
                view.update(cx, |this, cx| {
                    this.open_import_modal(ImportTab::Legacy, w, cx);
                    if let Some(ActiveModal::Import(st)) = this.modal.as_mut() {
                        st.source_path = Some(backup_path_clone.clone());
                        st.encrypted_backup_path = Some(backup_path_clone);
                        st.backup_unlocked = false;
                        st.unlocking_backup = false;
                        let fh = st.backup_passphrase_input.focus_handle(cx);
                        w.focus(&fh, cx);
                    }
                });
                draw(w, cx);
                w.dispatch_event(key_down("enter", false), cx);
                draw(w, cx);
            })
            .unwrap();
            cx.background_executor()
                .timer(Duration::from_millis(20))
                .await;
            cx.update_window(handle.into(), |root, w, cx| {
                draw(w, cx);
                let view = root.downcast::<MainWindow>().unwrap();
                let this = view.read(cx);
                match &this.modal {
                    Some(ActiveModal::Import(st)) => {
                        assert_eq!(
                            st.status_error.as_deref(),
                            Some("Enter the backup passphrase.")
                        );
                    }
                    _ => panic!("expected import modal"),
                }
                w.remove_window();
            })
            .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert_eq!(storage.load_accounts().unwrap()[0].name, "Renamed#NA1");
}

#[test]
#[ignore = "requires a Windows desktop with a graphics device"]
fn pending_enrollment_recovery_and_failed_cut_preserve_data() {
    let dir = tempfile::tempdir().unwrap();
    let storage = AppStorage::from_dir(dir.path().into());
    let vault = storage.open_vault().unwrap();

    let mut pending = Account::new("Recovered#NA1", "JBSWY3DPEHPK3PXP");
    pending.puuid = Some("puuid-recovered".into());
    storage.stage_enrollment(&pending).unwrap();

    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (tx, fcm_rx) = async_channel::unbounded();
    let deps = WindowDependencies {
        accounts: vault,
        api: RiotApiClient::new().unwrap(),
        runtime: runtime.handle().clone(),
        fcm: FcmServiceHandle::start(runtime.handle(), storage.clone(), tx),
        storage: storage.clone(),
        fcm_rx,
        cmd_rx: async_channel::unbounded().1,
        window_visible: Arc::new(AtomicBool::new(false)),
    };

    gpui_platform::application().run(move |cx| {
        let open = cx.open_window(
            WindowOptions {
                show: false,
                focus: false,
                ..Default::default()
            },
            move |w, cx| cx.new(|cx| MainWindow::new(deps, w, cx)),
        );
        cx.spawn(async move |cx| {
            let handle = open.await.unwrap();

            // Startup recovery enters Retry mode with warning, and clicking Retry commits the seed
            // into accounts.dat and clears pending-enrollment.dat.
            cx.update_window(handle.into(), |root, w, cx| {
                let view = root.downcast::<MainWindow>().unwrap();
                assert!(matches!(
                    view.read(cx).login,
                    LoginState::Retry { staged: true, .. }
                ));
                view.update(cx, |this, cx| this.start_add_via_login(w, cx));
                assert!(matches!(view.read(cx).login, LoginState::Finishing));
                assert_eq!(view.read(cx).accounts.len(), 1);
                assert_eq!(view.read(cx).accounts[0].name, "Recovered#NA1");
            })
            .unwrap();

            // A failing private clipboard copy must NOT delete selected text on Ctrl+X.
            let secret_input = cx
                .update_window(handle.into(), |_, w, cx| {
                    let input = cx.new(|cx| {
                        let mut f = TextInput::new("Secret", cx).with_secret_copy(|_, _| false);
                        f.set_value("TOPSECRETSEED", cx);
                        f.select_all(cx);
                        f
                    });
                    let fh = input.focus_handle(cx);
                    w.focus(&fh, cx);
                    input
                })
                .unwrap();

            let open_input = cx.open_window(
                WindowOptions {
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                move |w, cx| {
                    let fh = secret_input.focus_handle(cx);
                    w.focus(&fh, cx);
                    secret_input
                },
            );
            let input_win = open_input.await.unwrap();
            cx.update_window(input_win.into(), |root, w, cx| {
                draw(w, cx);
                w.dispatch_event(key_down("x", true), cx);
                draw(w, cx);
                let field = root.downcast::<TextInput>().unwrap();
                assert_eq!(
                    field.read(cx).value(),
                    "TOPSECRETSEED",
                    "failed private cut must leave selected text intact"
                );
                w.remove_window();
            })
            .unwrap();

            cx.update_window(handle.into(), |_, w, _| w.remove_window())
                .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(storage.pending_enrollment().unwrap().is_none());
    let saved = storage.load_accounts().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].name, "Recovered#NA1");
    assert_eq!(saved[0].seed, "JBSWY3DPEHPK3PXP");
}

#[test]
#[ignore = "requires a Windows desktop with a graphics device"]
fn duplicate_recovery_clears_staging_and_busy_export_blocks_close() {
    let dir = tempfile::tempdir().unwrap();
    let storage = AppStorage::from_dir(dir.path().into());
    let mut vault = storage.open_vault().unwrap();
    // Existing manual TOTP-only card without a PUUID sharing the same seed.
    vault
        .replace(vec![Account::new("Manual#NA1", "JBSWY3DPEHPK3PXP")])
        .unwrap();

    let mut pending = Account::new("Manual#NA1", "JBSWY3DPEHPK3PXP");
    pending.puuid = Some("puuid-same-seed".into());
    storage.stage_enrollment(&pending).unwrap();

    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (tx, fcm_rx) = async_channel::unbounded();
    let deps = WindowDependencies {
        accounts: vault,
        api: RiotApiClient::new().unwrap(),
        runtime: runtime.handle().clone(),
        fcm: FcmServiceHandle::start(runtime.handle(), storage.clone(), tx),
        storage: storage.clone(),
        fcm_rx,
        cmd_rx: async_channel::unbounded().1,
        window_visible: Arc::new(AtomicBool::new(true)),
    };

    gpui_platform::application().run(move |cx| {
        let open = cx.open_window(
            WindowOptions {
                show: false,
                focus: false,
                ..Default::default()
            },
            move |w, cx| cx.new(|cx| MainWindow::new(deps, w, cx)),
        );
        cx.spawn(async move |cx| {
            let handle = open.await.unwrap();
            cx.update_window(handle.into(), |root, w, cx| {
                let view = root.downcast::<MainWindow>().unwrap();
                // Matching seed clears stale pending-enrollment.dat instead of looping in Retry.
                assert!(matches!(view.read(cx).login, LoginState::Idle));

                // Busy Export modal blocks close_modal() and keeps flyout open on focus loss.
                view.update(cx, |this, cx| {
                    this.open_export_modal(w, cx);
                    if let Some(ActiveModal::Export(st)) = this.modal.as_mut() {
                        st.busy = true;
                    }
                    assert!(this.should_keep_open_on_focus_loss());
                    this.close_modal(cx);
                    assert!(matches!(this.modal, Some(ActiveModal::Export(_))));

                    if let Some(ActiveModal::Export(st)) = this.modal.as_mut() {
                        st.busy = false;
                    }
                    this.close_modal(cx);
                    assert!(this.modal.is_none());
                });
                w.remove_window();
            })
            .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(storage.pending_enrollment().unwrap().is_none());
}
