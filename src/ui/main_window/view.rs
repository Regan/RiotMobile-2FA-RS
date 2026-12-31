use gpui::{ClipboardItem, Context, Render, Window, WindowControlArea, div, prelude::*, px};

use super::{Account, ActiveModal, FcmStatus, ImportTab, MainWindow};
use crate::core::auth_totp::format_code_spaced;
use crate::core::share::export_account;
use crate::ui::countdown_ring::countdown_ring;
use crate::ui::modals::render_modal_overlay;
use crate::ui::scrollbar::vertical_scrollbar;
use crate::ui::theme;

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
            .filter(|(_, a)| q_lower.is_empty() || a.name.to_ascii_lowercase().contains(&q_lower))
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
                            .child(if self.login_busy {
                                "Signing in…"
                            } else {
                                "+ Add"
                            }),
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
                                    .hover(|s| {
                                        s.bg(theme::btn_hover()).border_color(theme::accent())
                                    })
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
        let code_for_pin_copy = raw_code.clone();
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
                                        div().w(px(6.0)).h(px(6.0)).rounded_full().bg(badge_color),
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
                                        .hover(|s| {
                                            s.bg(theme::btn_hover()).border_color(theme::accent())
                                        })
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
                                    if code_for_pin_copy != "ERROR" && code_for_pin_copy != "------"
                                    {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            code_for_pin_copy.clone(),
                                        ));
                                        this.show_toast("Copied to clipboard", cx);
                                    }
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
                                    .hover(|s| {
                                        s.bg(theme::btn_hover()).border_color(theme::accent())
                                    })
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
