use super::MainWindow;
use crate::core::{models::Account, storage::AppStorage};
use crate::net::{fcm::FcmServiceHandle, riot_api::RiotApiClient};
use crate::ui::{main_window::WindowDependencies, theme};
use gpui::{
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, WindowOptions, point,
    px, size,
};
use gpui::{Window, prelude::*};
use std::{
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

#[test]
#[ignore = "requires a Windows desktop with a graphics device"]
fn reorder_accounts_in_hidden_window() {
    let dir = tempfile::tempdir().unwrap();
    let storage = AppStorage::from_dir(dir.path().into());
    let mut accounts = storage.open_vault().unwrap();
    accounts
        .replace(vec![
            Account::new("one", "MZXW6YTB"),
            Account::new("two", "JBSWY3DP"),
        ])
        .unwrap();
    // Never drive this runtime, so the app's network tasks stay dormant.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (tx, fcm_rx) = async_channel::unbounded();
    let deps = WindowDependencies {
        accounts,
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
            for _ in 0..100 {
                cx.background_executor()
                    .timer(Duration::from_millis(10))
                    .await;
                if cx
                    .update_window(handle.into(), |_, w, _| w.viewport_size() == viewport)
                    .unwrap()
                {
                    break;
                }
            }
            cx.update_window(handle.into(), |_, w, cx| {
                let draw = |w: &mut Window, cx: &mut gpui::App| {
                    w.refresh();
                    w.draw(cx).clear(cx);
                };
                draw(w, cx);
                draw(w, cx);
                let down = |position| {
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position,
                        click_count: 1,
                        ..Default::default()
                    })
                };
                let up = |position| {
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position,
                        click_count: 1,
                        ..Default::default()
                    })
                };
                // Exercise both insertion edges and finish with the second account on top.
                for (start, end) in [(116.0, 243.0), (243.0, 116.0), (116.0, 243.0)] {
                    w.dispatch_event(down(point(px(34.0), px(start))), cx);
                    let target = point(px(102.0), px(end));
                    for position in [point(px(36.0), px(start + 8.0)), target] {
                        w.dispatch_event(
                            PlatformInput::MouseMove(MouseMoveEvent {
                                position,
                                pressed_button: Some(MouseButton::Left),
                                ..Default::default()
                            }),
                            cx,
                        );
                        draw(w, cx);
                    }
                    w.dispatch_event(up(target), cx);
                    draw(w, cx);
                }
                w.remove_window();
            })
            .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    let saved = storage.load_accounts().unwrap();
    assert_eq!(saved[0].name, "two");
    assert_eq!(saved[1].name, "one");
}
