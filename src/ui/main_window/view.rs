use gpui::{Context, Render, Window, div, prelude::*, px};

use super::{AccountKey, ActiveModal, FcmStatus, ImportTab, MainWindow};
use crate::core::auth_totp::{detected_clock_skew_secs, format_code_spaced};
use crate::core::share::export_account_with_options;
use crate::ui::countdown_ring::countdown_ring;
use crate::ui::modals::render_modal_overlay;
use crate::ui::scrollbar::vertical_scrollbar;
use crate::ui::tooltip::{icon_button, tooltip};
use crate::ui::{icons, theme};

#[cfg(test)]
mod menu_tests;

struct DragLabel(String);

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .shadow_lg()
            .bg(theme::accent())
            .text_color(theme::win_bg())
            .text_sm()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(icons::drag_grip())
            .child(div().max_w(px(210.0)).truncate().child(self.0.clone()))
    }
}

impl Render for MainWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (push_label, push_color, push_hint) = match self.fcm_status {
            FcmStatus::Connected => ("Push", theme::success(), "Connected to push notifications"),
            FcmStatus::Connecting => (
                "Syncing",
                theme::accent(),
                "Connecting to push notifications",
            ),
            FcmStatus::Reconnecting => (
                "Syncing",
                theme::accent(),
                "Reconnecting to push notifications",
            ),
            FcmStatus::Offline => ("Offline", theme::muted(), "Push offline. Codes still work."),
        };

        if !cx.has_active_drag() {
            self.dragging_account = None;
        }
        let drag_from = self
            .dragging_account
            .and_then(|key| self.accounts.index_of(key).ok());
        let q_lower = self.filter_query.trim().to_lowercase();
        let card_elements: Vec<_> = self
            .accounts
            .iter()
            .enumerate()
            .filter(|(_, account)| {
                q_lower.is_empty() || account.name.to_lowercase().contains(&q_lower)
            })
            .map(|(index, _)| {
                self.render_account_card(index, drag_from, cx)
                    .into_any_element()
            })
            .collect();
        let has_filtered = !card_elements.is_empty();

        let clock_skew = (!self.clock_skew_dismissed)
            .then(detected_clock_skew_secs)
            .flatten();

        div()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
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
                    if this.menu_account.is_some() {
                        this.menu_account = None;
                        cx.notify();
                    }
                }),
            )
            // 1. Custom Frameless Draggable Titlebar (36px)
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
                                    .id(("push-status", self.fcm_status as u32))
                                    .aria_label(push_hint)
                                    .tooltip(tooltip(push_hint))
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
                                        div().w(px(6.0)).h(px(6.0)).rounded_full().bg(push_color),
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
                                icon_button("title-min", "Minimize")
                                    .h(px(24.0))
                                    .rounded(px(5.0))
                                    .text_xs()
                                    .text_color(theme::muted())
                                    .hover(|s| s.bg(theme::card_hover()).text_color(theme::text()))
                                    .on_click(|_, window, _| {
                                        window.minimize_window();
                                    })
                                    .child("—"),
                            )
                            .child(
                                icon_button("title-close", "Close")
                                    .h(px(24.0))
                                    .rounded(px(5.0))
                                    .text_xs()
                                    .text_color(theme::muted())
                                    .hover(|s| s.bg(theme::danger_bg()).text_color(theme::danger()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.hide_to_tray(window, cx);
                                    }))
                                    .child(icons::close()),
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
                            .tooltip(tooltip(if self.login_busy {
                                "Cancel the in-progress browser sign-in"
                            } else {
                                "Sign in to Riot in your browser to add an account"
                            }))
                            .h(px(32.0))
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .bg(if self.login_busy {
                                theme::danger_bg()
                            } else {
                                theme::btn_primary_bg()
                            })
                            .border_1()
                            .border_color(if self.login_busy {
                                theme::danger_border()
                            } else {
                                theme::btn_primary_border()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if self.login_busy {
                                theme::danger()
                            } else {
                                theme::btn_primary_text()
                            })
                            .cursor_pointer()
                            .hover(|s| {
                                if self.login_busy {
                                    s.border_color(theme::danger())
                                } else {
                                    s.bg(theme::btn_primary_hover())
                                }
                            })
                            .flex_none()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start_add_via_login(window, cx);
                            }))
                            .child(if self.login_busy {
                                "Cancel login"
                            } else {
                                "+ Add"
                            }),
                    ),
            )
            // Optional Clock-Skew Warning Banner
            .when_some(clock_skew, |el, skew| {
                let dir = if skew > 0 { "ahead" } else { "behind" };
                let secs = skew.abs();
                el.child(
                    div()
                        .mx(px(12.0))
                        .mb(px(8.0))
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(8.0))
                        .bg(theme::warn_bg())
                        .border_1()
                        .border_color(theme::warn_border())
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
                                .text_color(theme::warn())
                                .child(format!(
                                    "Windows clock is {secs}s {dir} — 2FA codes may be rejected."
                                )),
                        )
                        .child(
                            div()
                                .id("clock-skew-dismiss")
                                .tooltip(tooltip("Dismiss clock warning for this session"))
                                .px(px(4.0))
                                .text_xs()
                                .text_color(theme::warn())
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clock_skew_dismissed = true;
                                    cx.notify();
                                }))
                                .child("✕"),
                        ),
                )
            })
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
                                .child(format!("Found {count} account(s) in Riot2FA (Python)")),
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
                                        .tooltip(tooltip("Dismiss the Riot2FA import suggestion"))
                                        .px(px(4.0))
                                        .text_xs()
                                        .text_color(theme::subtext())
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.update_settings(
                                                |settings| settings.legacy_import_dismissed = true,
                                                cx,
                                            ) {
                                                this.legacy_banner_count = None;
                                                cx.notify();
                                            }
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
                    .child(vertical_scrollbar("accounts-scrollbar", &self.scroll_state)),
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
                                icon_button("dock-settings", "Settings")
                                    .bg(theme::btn_bg())
                                    .border_1()
                                    .border_color(theme::border_strong())
                                    .text_xs()
                                    .text_color(theme::subtext())
                                    .hover(|s| s.bg(theme::btn_hover()).text_color(theme::text()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_settings_modal(cx);
                                    }))
                                    .child("⚙"),
                            )
                            .child(vault_status(self.accounts.len())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("dock-import")
                                    .tooltip(tooltip(
                                        "Import from Riot2FA, a share code, or a seed",
                                    ))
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
                                    .tooltip(tooltip(
                                        "Scan an on-screen QR code, then choose an account",
                                    ))
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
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
                                    .hover(|s| {
                                        s.bg(theme::btn_hover()).border_color(theme::accent())
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.start_qr_scan(None, window, cx);
                                    }))
                                    .child(icons::qr())
                                    .child("Scan QR"),
                            ),
                    ),
            )
            // In-Window Modal Backdrop & Content
            .when_some(self.modal.as_ref(), |el, modal| {
                el.child(render_modal_overlay(modal, self, cx))
            })
            // Floating Toast Overlay (rendered above modals so Settings/dialog toasts stay visible)
            .when_some(self.toast_text.clone(), |el, txt| {
                let bottom_offset = if self.modal.is_some() { 82.0 } else { 52.0 };
                el.child(
                    div()
                        .absolute()
                        .bottom(px(bottom_offset))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px(px(14.0))
                                .py(px(6.0))
                                .rounded(px(8.0))
                                .shadow_lg()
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
    }
}

impl MainWindow {
    fn copy_code(&mut self, key: AccountKey, cx: &mut Context<Self>) {
        if let Some(account) = self.accounts.lookup(key)
            && let Ok(code) = crate::core::auth_totp::get_code(&account.seed)
        {
            self.copy_secret_text(&code, Some("Copied to clipboard"), cx);
        }
    }

    fn render_account_card(
        &self,
        orig_idx: usize,
        drag_from: Option<usize>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let acc = &self.accounts[orig_idx];
        let key = self.accounts.key(orig_idx);
        let id = key.id;
        let is_pinned = self.pinned_accounts.contains(&id);
        let is_revealed = is_pinned
            || (self.modal.is_none()
                && drag_from.is_none()
                && self.hovered_account == Some(id)
                && !self.scroll_state.is_dragging());
        let menu_open = self.menu_account == Some(id);

        let has_push = acc.has_push_capability();
        let has_qr = acc.has_qr_capability();
        let sso_expired = acc.is_sso_known_expired();
        let (badge_text, badge_color, badge_hint) = if sso_expired {
            (
                "Session expired",
                theme::warn(),
                "Codes still work. Refresh the session from ⋮.",
            )
        } else if has_push {
            (
                "Push · QR",
                theme::success(),
                "This account supports push approvals and QR sign-in.",
            )
        } else if has_qr {
            (
                "QR",
                theme::success(),
                "QR sign-in available. Refresh the session to set up push.",
            )
        } else {
            (
                "TOTP only",
                theme::muted(),
                "Use ⋮ → Refresh Session to set up push approvals.",
            )
        };

        let can_drag = self.filter_query.trim().is_empty() && self.accounts.len() > 1;
        let formatted_code = if is_revealed {
            format_code_spaced(&self.cached_codes[orig_idx])
        } else {
            "••• •••".to_string()
        };
        let rem_frac = self.remaining_frac;
        let rem_secs = self.remaining_secs;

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
            .id(("account-card", orig_idx))
            .flex_none()
            .when_some(drag_from, |card, from| {
                if from == orig_idx {
                    return card.opacity(0.42).border_color(theme::accent());
                }
                // move_to inserts before an earlier row and after a later one.
                // An inset stripe stays visible even at the scroll viewport edges.
                let offset = if from > orig_idx { 5.0 } else { -5.0 };
                card.drag_over::<AccountKey>(move |style, _, _, _| {
                    style
                        .bg(theme::btn_primary_bg())
                        .border_color(theme::accent())
                        .shadow(vec![
                            gpui::BoxShadow::new(px(0.0), px(offset), theme::accent_hsla()).inset(),
                        ])
                })
            })
            .when(can_drag, |card| {
                card.on_drop(cx.listener(move |this, source: &AccountKey, _, cx| {
                    if this.modal.is_none() && this.filter_query.trim().is_empty() {
                        this.edit_accounts(cx, |book| book.move_to(*source, key));
                    }
                }))
            })
            // Top Row: Account Name + Capability + Direct QR Button + ⋮ Menu
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .when(can_drag, |row| {
                        let label = acc.name.clone();
                        let view = cx.weak_entity();
                        row.child(
                            icon_button(
                                ("account-handle", orig_idx),
                                "Drag onto another card to reorder",
                            )
                            .w(px(20.0))
                            .h(px(32.0))
                            .flex_none()
                            .cursor_grab()
                            .text_color(theme::subtext())
                            .hover(|s| s.text_color(theme::accent()))
                            .on_drag(key, move |&source, _, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.dragging_account = Some(source);
                                    cx.notify();
                                });
                                cx.new(|_| DragLabel(label.clone()))
                            })
                            .child(icons::drag_grip()),
                        )
                    })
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
                                    .id(("account-status", orig_idx))
                                    .tooltip(tooltip(badge_hint))
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .mt(px(2.0))
                                    .child(
                                        div().w(px(6.0)).h(px(6.0)).rounded_full().bg(badge_color),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(badge_color)
                                            .truncate()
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
                                    icon_button(("card-qr", orig_idx), "Scan QR for this account")
                                        .bg(theme::btn_bg())
                                        .border_1()
                                        .border_color(theme::border_strong())
                                        .text_xs()
                                        .text_color(theme::accent())
                                        .hover(|s| {
                                            s.bg(theme::btn_hover()).border_color(theme::accent())
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.start_qr_scan(Some(key), window, cx);
                                        }))
                                        .child(icons::qr()),
                                )
                            })
                            .child(account_menu_button(
                                orig_idx,
                                cx.listener(move |this, _, _, cx| {
                                    this.menu_account =
                                        (this.menu_account != Some(id)).then_some(id);
                                    cx.notify();
                                }),
                                menu_open.then(|| Self::account_menu(orig_idx, key, cx)),
                            )),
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
                            .tooltip(tooltip(if is_pinned {
                                "Click to unpin, then move away to hide the code"
                            } else {
                                "Click to copy the code and keep it visible"
                            }))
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
                                    this.hovered_account = Some(id);
                                } else if this.hovered_account == Some(id) {
                                    this.hovered_account = None;
                                }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.pinned_accounts.remove(&id) && this.accounts.current(key) {
                                    this.pinned_accounts.insert(id);
                                    this.copy_code(key, cx);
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
                                    .child(formatted_code),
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
                                    .tooltip(tooltip("Copy the current six-digit code"))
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
                                    .hover(|s| {
                                        s.bg(theme::btn_hover()).border_color(theme::accent())
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.copy_code(key, cx);
                                    }))
                                    .child("⧉ Copy"),
                            )
                            .child(countdown_ring(orig_idx, rem_frac, rem_secs)),
                    ),
            )
    }

    fn account_menu(orig_idx: usize, key: AccountKey, cx: &mut Context<Self>) -> impl IntoElement {
        account_menu_panel(orig_idx)
            .child(menu_item(
                ("m-rereg-push", orig_idx),
                "Re-register Push",
                "Make this PC the push device for this account",
                theme::accent(),
                cx.listener(move |this, _, window, cx| {
                    this.menu_account = None;
                    this.reregister_push_single(key, window, cx);
                }),
            ))
            .child(menu_item(
                ("m-refresh-login", orig_idx),
                "Refresh Session (Login)",
                "Sign in again and keep the existing 2FA seed",
                theme::text(),
                cx.listener(move |this, _, window, cx| {
                    this.menu_account = None;
                    this.refresh_session_via_login(key, window, cx);
                }),
            ))
            .child(menu_item(
                ("m-rename", orig_idx),
                "Rename",
                "Edit the display name for this account",
                theme::text(),
                cx.listener(move |this, _, window, cx| {
                    this.open_rename_modal(key, window, cx);
                }),
            ))
            .child(div().my(px(4.0)).h(px(1.0)).bg(theme::border()))
            .child(menu_item(
                ("m-view", orig_idx),
                "View Seed",
                "Reveal the secret used to generate codes",
                theme::text(),
                cx.listener(move |this, _, _, cx| {
                    this.menu_account = None;
                    let Some(account) = this.accounts.lookup(key) else {
                        return;
                    };
                    this.modal = Some(ActiveModal::ViewSeed {
                        name: account.name.clone(),
                        seed: account.seed.clone(),
                        copied: false,
                    });
                    cx.notify();
                }),
            ))
            .child(menu_item(
                ("m-copy-seed", orig_idx),
                "Copy Seed",
                "Copy the secret seed to the clipboard. Keep it private.",
                theme::text(),
                cx.listener(move |this, _, _, cx| {
                    this.menu_account = None;
                    let Some(seed) = this.accounts.lookup(key).map(|a| a.seed.clone()) else {
                        return;
                    };
                    this.copy_secret_text(&seed, Some("Copied Base32 seed"), cx);
                }),
            ))
            .child(menu_item(
                ("m-share", orig_idx),
                "Share Account",
                "Export a RIOT2FA1 share code for one account. Keep it private.",
                theme::text(),
                cx.listener(move |this, _, _, cx| {
                    this.menu_account = None;
                    let Some(account) = this.accounts.lookup(key) else {
                        return;
                    };
                    let has_session = account.has_sso() || account.access_token.is_some();
                    let include_session = has_session;
                    match export_account_with_options(account, include_session) {
                        Ok(code) => {
                            this.modal = Some(ActiveModal::Share {
                                key,
                                name: account.name.clone(),
                                code,
                                has_session,
                                include_session,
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
                "Review removal from this PC’s vault",
                theme::danger(),
                cx.listener(move |this, _, _, cx| {
                    this.menu_account = None;
                    let Some(account) = this.accounts.lookup(key) else {
                        return;
                    };
                    this.modal = Some(ActiveModal::RemoveConfirm {
                        key,
                        name: account.name.clone(),
                    });
                    cx.notify();
                }),
            ))
    }
}

fn vault_status(count: usize) -> impl IntoElement {
    const HINT: &str = "Windows encrypts your saved accounts using DPAPI.";
    let noun = if count == 1 { "account" } else { "accounts" };
    div()
        .id("dock-vault")
        .aria_label(format!("{count} {noun}. {HINT}"))
        .tooltip(tooltip(HINT))
        .text_xs()
        .text_color(theme::subtext())
        .whitespace_nowrap()
        .child(format!("🔒 {count} {noun}"))
}

fn account_menu_button(
    index: usize,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    menu: Option<impl IntoElement>,
) -> impl IntoElement {
    use gpui::{Anchor, AnchoredPositionMode, Bounds, anchored, deferred, point, size};

    let side = px(26.0);
    div()
        .relative()
        .size(side)
        .flex()
        .child(
            icon_button(("card-menu-btn", index), "Account actions")
                .size_full()
                .text_sm()
                .text_color(theme::muted())
                .hover(|s| s.bg(theme::card_hover()).text_color(theme::text()))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(on_click)
                .child("⋮"),
        )
        .when_some(menu, |el, menu| {
            // Keep the menu attached to the scrolling button and flip above it when needed.
            el.child(deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Local)
                    .attach(
                        Bounds::new(Default::default(), size(side, side)),
                        Anchor::BottomRight,
                    )
                    .anchor(Anchor::TopRight)
                    .offset(point(px(0.0), px(4.0)))
                    .child(menu),
            ))
        })
}

fn account_menu_panel(index: usize) -> gpui::Stateful<gpui::Div> {
    div()
        .id(("card-menu-pop", index))
        .flex_none()
        .occlude()
        .w(px(184.0))
        .py(px(4.0))
        .rounded(px(8.0))
        .bg(theme::title_bg())
        .border_1()
        .border_color(theme::border_strong())
        .flex()
        .flex_col()
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn menu_item(
    id: (&'static str, usize),
    label: &'static str,
    hint: &'static str,
    color: gpui::Rgba,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .tooltip(tooltip(hint))
        .px(px(12.0))
        .py(px(6.0))
        .text_xs()
        .text_color(color)
        .cursor_pointer()
        .hover(|s| s.bg(theme::card_hover()))
        .on_click(on_click)
        .child(label)
}
