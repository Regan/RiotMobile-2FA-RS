use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{Local, TimeZone};
use gpui::{
    App, Bounds, Context, FocusHandle, Focusable, KeyDownEvent, Render, Window, WindowBounds,
    WindowControlArea, WindowKind, WindowOptions, div, prelude::*, px, size,
};

use crate::core::errors::ApiError;
use crate::core::models::{Account, MfaPushPayload};
use crate::net::riot_api::RiotApiClient;
use crate::platform::window_ext::{
    hwnd_from_gpui_window, set_exclude_from_capture, set_window_topmost,
};
use crate::ui::theme;
use crate::ui::tooltip::tooltip;

pub const PUSH_TTL_SECS: i64 = 180;

#[derive(Debug, Clone)]
pub enum PromptFinishedEvent {
    Handled {
        suuid: Option<String>,
        account_name: String,
        location: String,
        time_text: String,
        outcome: &'static str,
    },
    Dismissed {
        suuid: Option<String>,
        account_name: String,
        location: String,
        time_text: String,
    },
}

pub struct MfaPromptWindow {
    focus_handle: FocusHandle,
    push: MfaPushPayload,
    account: Account,
    api: RiotApiClient,
    runtime: tokio::runtime::Handle,
    finished_tx: async_channel::Sender<PromptFinishedEvent>,
    location_text: String,
    maps_url: Option<String>,
    time_text: String,
    remaining_secs: Option<i64>,
    status_text: Option<String>,
    busy: bool,
    outcome_sent: bool,
}

impl MfaPromptWindow {
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        push: MfaPushPayload,
        account: Account,
        api: RiotApiClient,
        runtime: tokio::runtime::Handle,
        finished_tx: async_channel::Sender<PromptFinishedEvent>,
        hide_from_capture: bool,
        reverse_geocode_enabled: bool,
        cx: &mut App,
    ) {
        let bounds = Bounds::centered(None, size(px(390.0), px(274.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            kind: WindowKind::Floating,
            is_resizable: false,
            is_minimizable: false,
            focus: true,
            show: true,
            ..Default::default()
        };

        cx.open_window(options, move |window, cx| {
            if let Some(hwnd) = hwnd_from_gpui_window(window) {
                set_window_topmost(hwnd, true);
                if hide_from_capture {
                    set_exclude_from_capture(hwnd, true);
                }
            }
            cx.new(|cx| {
                Self::new(
                    push,
                    account,
                    api,
                    runtime,
                    finished_tx,
                    reverse_geocode_enabled,
                    window,
                    cx,
                )
            })
        })
        .detach_and_log_err(cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn new(
        push: MfaPushPayload,
        account: Account,
        api: RiotApiClient,
        runtime: tokio::runtime::Handle,
        finished_tx: async_channel::Sender<PromptFinishedEvent>,
        reverse_geocode_enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        // Keep the result receiver alive while Riot is processing a response,
        // including when Windows sends a native close request (Alt+F4).
        let prompt = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            prompt.upgrade().is_none_or(|view| !view.read(cx).busy)
        });

        let time_text = format_attempted_time(push.attempted_at);
        let remaining_secs = compute_remaining_secs(push.attempted_at);
        let (location_text, maps_url) = match (
            push.geolocation_latitude.clone(),
            push.geolocation_longitude.clone(),
        ) {
            (Some(lat), Some(lon)) => {
                let url = format!("https://www.google.com/maps?q={lat},{lon}");
                let initial = if reverse_geocode_enabled {
                    "Locating…".to_string()
                } else {
                    format!("{lat}, {lon}")
                };
                (initial, Some(url))
            }
            _ => ("Unknown".to_string(), None),
        };

        // Start async Nominatim reverse-geocoding if enabled and coordinates exist.
        if reverse_geocode_enabled
            && let (Some(lat), Some(lon)) = (
                push.geolocation_latitude.clone(),
                push.geolocation_longitude.clone(),
            )
        {
            let api_clone = api.clone();
            let rt = runtime.clone();
            cx.spawn_in(window, async move |this, cx| {
                let fallback = format!("{lat}, {lon}");
                let resolved = rt
                    .spawn(async move { api_clone.reverse_geocode(&lat, &lon).await })
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or(fallback);
                let _ = this.update(cx, |view, cx| {
                    view.location_text = resolved;
                    cx.notify();
                });
            })
            .detach();
        }

        // Update remaining TTL every second when the push carries an attempt timestamp.
        if push.attempted_at.is_some() {
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let keep_going = this
                        .update(cx, |view, cx| {
                            view.remaining_secs = compute_remaining_secs(view.push.attempted_at);
                            if view.remaining_secs == Some(0) && !view.busy {
                                view.status_text = Some("This login request has expired.".into());
                            }
                            cx.notify();
                            view.remaining_secs.is_some_and(|s| s > 0)
                        })
                        .unwrap_or(false);
                    if !keep_going {
                        break;
                    }
                }
            })
            .detach();
        }

        Self {
            focus_handle,
            push,
            account,
            api,
            runtime,
            finished_tx,
            location_text,
            maps_url,
            time_text,
            remaining_secs,
            status_text: None,
            busy: false,
            outcome_sent: false,
        }
    }

    fn is_expired(&self) -> bool {
        self.remaining_secs == Some(0)
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, _cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            self.dismiss(window);
        }
    }

    fn respond(&mut self, approve: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.is_expired() {
            return;
        }
        let (Some(suuid), Some(cluster), Some(puuid)) = (
            self.push.suuid.clone(),
            self.push.cluster.clone(),
            self.push
                .puuid
                .clone()
                .or_else(|| self.account.puuid.clone()),
        ) else {
            self.status_text = Some("Missing push session metadata.".to_string());
            cx.notify();
            return;
        };

        self.busy = true;
        self.status_text = Some(if approve {
            "Allowing…".to_string()
        } else {
            "Refusing…".to_string()
        });
        cx.notify();

        let api = self.api.clone();
        let seed = self.account.seed.clone();
        let rt = self.runtime.clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = rt
                .spawn(async move {
                    api.respond_to_mfa(&suuid, &cluster, &puuid, &seed, approve)
                        .await
                })
                .await;

            let _ = this.update_in(cx, |view, window, cx| match res {
                Ok(Ok(_)) => {
                    view.outcome_sent = true;
                    let _ = view.finished_tx.try_send(PromptFinishedEvent::Handled {
                        suuid: view.push.suuid.clone(),
                        account_name: view.push.display_riot_id(&view.account.name),
                        location: view.location_text.clone(),
                        time_text: view.time_text.clone(),
                        outcome: if approve { "approved" } else { "denied" },
                    });
                    window.remove_window();
                }
                Ok(Err(err)) => {
                    view.busy = false;
                    let expired = err
                        .downcast_ref::<ApiError>()
                        .and_then(|e| e.status)
                        .is_some_and(|code| matches!(code, 400 | 404 | 409 | 410));
                    view.status_text = Some(if expired {
                        "This attempt expired or was already handled.".to_string()
                    } else {
                        format!("Could not respond: {err}")
                    });
                    cx.notify();
                }
                Err(_) => {
                    view.busy = false;
                    view.status_text = Some("Background worker error. Try again.".to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn dismiss(&mut self, window: &mut Window) {
        if self.busy {
            return;
        }
        if !self.outcome_sent {
            self.outcome_sent = true;
            let _ = self.finished_tx.try_send(PromptFinishedEvent::Dismissed {
                suuid: self.push.suuid.clone(),
                account_name: self.push.display_riot_id(&self.account.name),
                location: self.location_text.clone(),
                time_text: self.time_text.clone(),
            });
        }
        window.remove_window();
    }
}

impl Drop for MfaPromptWindow {
    fn drop(&mut self) {
        if !self.outcome_sent {
            let _ = self.finished_tx.try_send(PromptFinishedEvent::Dismissed {
                suuid: self.push.suuid.clone(),
                account_name: self.push.display_riot_id(&self.account.name),
                location: self.location_text.clone(),
                time_text: self.time_text.clone(),
            });
        }
    }
}

impl Focusable for MfaPromptWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for MfaPromptWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let who = self.push.display_riot_id(&self.account.name);
        let maps_url = self.maps_url.clone();
        let expired = self.is_expired();
        let expiry_display = self.remaining_secs.map(|secs| {
            if secs <= 0 {
                ("Expired".to_string(), theme::danger())
            } else if secs < 60 {
                (
                    format!("{secs}s"),
                    if secs <= 30 {
                        theme::warn()
                    } else {
                        theme::subtext()
                    },
                )
            } else {
                (
                    format!("{}m {:02}s", secs / 60, secs % 60),
                    theme::subtext(),
                )
            }
        });

        div()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::win_bg())
            .border_1()
            .border_color(theme::border_strong())
            .text_color(theme::text())
            // Draggable custom titlebar (drag region kept separate from close button)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(34.0))
                    .bg(theme::title_bg())
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .h_full()
                            .pl(px(14.0))
                            .items_center()
                            .gap(px(8.0))
                            .window_control_area(WindowControlArea::Drag)
                            .child(
                                div()
                                    .w(px(7.0))
                                    .h(px(7.0))
                                    .rounded_full()
                                    .bg(theme::accent()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::subtext())
                                    .child("LOGIN ATTEMPT"),
                            ),
                    )
                    .child(
                        div()
                            .id("mfa-close")
                            .tooltip(tooltip(if self.busy { "Waiting for the response" } else { "Dismiss without answering the request" }))
                            .mr(px(8.0))
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .text_xs()
                            .text_color(theme::muted())
                            .when(!self.busy, |el| el.cursor_pointer()
                                .hover(|s| s.bg(theme::card_hover()).text_color(theme::text()))
                                .on_click(cx.listener(|this, _, window, _| this.dismiss(window))))
                            .when(self.busy, |el| el.opacity(0.4))
                            .child("✕"),
                    ),
            )
            // Body
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .p(px(18.0))
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::accent())
                                            .child("APPROVE SIGN-IN?"),
                                    )
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::text())
                                            .child(who),
                                    ),
                            )
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(6.0))
                                    .bg(theme::card_bg())
                                    .border_1()
                                    .border_color(theme::border())
                                    .text_xs()
                                    .text_color(theme::subtext())
                                    .child("FCM Push"),
                            ),
                    )
                    // Metadata card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .p(px(12.0))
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
                                                    .child(self.location_text.clone()),
                                            )
                                            .when_some(maps_url, |el, url| {
                                                el.child(
                                                    div()
                                                        .id("open-map-link")
                                                        .tooltip(tooltip("Open the sign-in location in Google Maps"))
                                                        .text_color(theme::accent())
                                                        .cursor_pointer()
                                                        .underline()
                                                        .on_click(move |_, _, _| {
                                                            let _ = open::that(&url);
                                                        })
                                                        .child("(map)"),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(div().text_color(theme::muted()).child("Time"))
                                    .child(
                                        div()
                                            .font_family(theme::MONO_FONT)
                                            .text_color(theme::subtext())
                                            .child(self.time_text.clone()),
                                    ),
                            )
                            .when_some(expiry_display, |el, (label, color)| {
                                el.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(div().text_color(theme::muted()).child("Expires in"))
                                        .child(
                                            div()
                                                .font_family(theme::MONO_FONT)
                                                .text_color(color)
                                                .child(label),
                                        ),
                                )
                            }),
                    )
                    .when_some(self.status_text.clone(), |el, st| {
                        el.child(div().text_xs().text_color(theme::warn()).child(st))
                    })
                    .child(div().flex_1())
                    // Buttons
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .when(expired, |el| el.opacity(0.45))
                            .child(
                                div()
                                    .id("btn-refuse")
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .py(px(8.0))
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(theme::border_strong())
                                    .bg(theme::btn_bg())
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .when(!expired, |el| {
                                        el.cursor_pointer().hover(|s| {
                                            s.bg(theme::danger_bg()).border_color(theme::danger())
                                        })
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.respond(false, window, cx);
                                    }))
                                    .child("Refuse"),
                            )
                            .child(
                                div()
                                    .id("btn-allow")
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .py(px(8.0))
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(theme::btn_primary_border())
                                    .bg(theme::btn_primary_bg())
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::btn_primary_text())
                                    .when(!expired, |el| {
                                        el.cursor_pointer().hover(|s| s.bg(theme::btn_primary_hover()))
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.respond(true, window, cx);
                                    }))
                                    .child("Allow"),
                            ),
                    ),
            )
    }
}

fn compute_remaining_secs(attempted_at_ms: Option<i64>) -> Option<i64> {
    let ms = attempted_at_ms?;
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let age = now_secs - (ms / 1000);
    Some((PUSH_TTL_SECS - age).max(0))
}

pub fn format_attempted_time(attempted_at_ms: Option<i64>) -> String {
    if let Some(ms) = attempted_at_ms
        && let Some(dt) = Local.timestamp_millis_opt(ms).single()
    {
        return dt.format("%-I:%M:%S %p").to_string();
    }
    "just now".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_attempted_time_with_am_pm() {
        assert_eq!(format_attempted_time(None), "just now");

        let morning = Local
            .with_ymd_and_hms(2026, 12, 31, 9, 5, 7)
            .single()
            .unwrap();
        assert_eq!(
            format_attempted_time(Some(morning.timestamp_millis())),
            "9:05:07 AM"
        );

        let evening = Local
            .with_ymd_and_hms(2026, 12, 31, 18, 42, 1)
            .single()
            .unwrap();
        assert_eq!(
            format_attempted_time(Some(evening.timestamp_millis())),
            "6:42:01 PM"
        );
    }

    #[test]
    #[ignore = "requires a Windows desktop with a graphics device"]
    fn busy_prompt_ignores_esc_and_close_until_finished() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let api = RiotApiClient::new().unwrap();
        let (tx, rx) = async_channel::bounded(4);
        let mut push = MfaPushPayload::from_json_map(serde_json::Map::new());
        push.suuid = Some("suuid-busy-test".into());
        push.cluster = Some("na".into());
        push.puuid = Some("puuid-1".into());
        let account = Account::new("Jett#NA1", "JBSWY3DPEHPK3PXP");

        gpui_platform::application().run(move |cx| {
            let rt_handle = runtime.handle().clone();
            let open = cx.open_window(
                WindowOptions {
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                move |window, cx| {
                    cx.new(|cx| {
                        MfaPromptWindow::new(push, account, api, rt_handle, tx, false, window, cx)
                    })
                },
            );
            cx.spawn(async move |cx| {
                let handle = open.await.unwrap();
                let esc = gpui::PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: gpui::Keystroke {
                        modifiers: gpui::Modifiers::default(),
                        key: "escape".to_string(),
                        key_char: None,
                    },
                    is_held: false,
                    prefer_character_input: false,
                });

                cx.update_window(handle.into(), |root, w, cx| {
                    let view = root.downcast::<MfaPromptWindow>().unwrap();
                    view.update(cx, |this, _| this.busy = true);
                    w.refresh();
                    w.draw(cx).clear(cx);
                    w.dispatch_event(esc.clone(), cx);
                    view.update(cx, |this, _| this.dismiss(w));
                    assert!(
                        rx.try_recv().is_err(),
                        "Esc and dismiss must not emit Dismissed while busy"
                    );

                    view.update(cx, |this, _| this.busy = false);
                    w.dispatch_event(esc, cx);
                })
                .unwrap();

                let event = rx.try_recv().expect("Esc should dismiss once not busy");
                assert!(matches!(
                    event,
                    PromptFinishedEvent::Dismissed {
                        suuid: Some(ref s),
                        ..
                    } if s == "suuid-busy-test"
                ));
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }
}
