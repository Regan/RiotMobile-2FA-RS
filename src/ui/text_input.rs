use gpui::{
    ClipboardItem, Context, FocusHandle, Focusable, KeyDownEvent, Pixels, Render, SharedString,
    Window, div, prelude::*, px,
};

use crate::ui::theme;

/// Lightweight, self-contained GPUI text input supporting typing, cursor movement,
/// paste (`Ctrl+V`), copy (`Ctrl+C`), clear (`Ctrl+A` + Backspace), and placeholder text.
pub struct TextInput {
    focus_handle: FocusHandle,
    value: String,
    cursor_char: usize,
    placeholder: SharedString,
    multiline: bool,
    min_height: Pixels,
    on_change: Option<Box<dyn Fn(&str, &mut Window, &mut AppContextShim)>>,
    on_submit: Option<Box<dyn Fn(&str, &mut Window, &mut AppContextShim)>>,
}

/// Type alias so callbacks can notify parent entities cleanly.
pub type AppContextShim = gpui::App;

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            value: String::new(),
            cursor_char: 0,
            placeholder: placeholder.into(),
            multiline: false,
            min_height: px(32.0),
            on_change: None,
            on_submit: None,
        }
    }

    pub fn multiline(mut self, height: Pixels) -> Self {
        self.multiline = true;
        self.min_height = height;
        self
    }

    pub fn with_on_change(
        mut self,
        cb: impl Fn(&str, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_change = Some(Box::new(cb));
        self
    }

    pub fn with_on_submit(
        mut self,
        cb: impl Fn(&str, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_submit = Some(Box::new(cb));
        self
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn set_value(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.value = text.into();
        self.cursor_char = self.value.chars().count();
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.value.clear();
        self.cursor_char = 0;
        cx.notify();
    }

    fn byte_index_for_char(&self, char_idx: usize) -> usize {
        self.value
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(self.value.len())
    }

    fn insert_str(&mut self, s: &str) {
        let filtered: String = if self.multiline {
            s.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            s.chars().filter(|c| *c != '\r' && *c != '\n').collect()
        };
        let byte_idx = self.byte_index_for_char(self.cursor_char);
        self.value.insert_str(byte_idx, &filtered);
        self.cursor_char += filtered.chars().count();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        let mut changed = false;

        if ctrl {
            match ks.key.as_str() {
                "v" | "V" => {
                    if let Some(clip) = cx.read_from_clipboard() {
                        if let Some(txt) = clip.text() {
                            self.insert_str(&txt);
                            changed = true;
                        }
                    }
                }
                "c" | "C" => {
                    if !self.value.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(self.value.clone()));
                    }
                }
                "x" | "X" => {
                    if !self.value.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(self.value.clone()));
                        self.value.clear();
                        self.cursor_char = 0;
                        changed = true;
                    }
                }
                "a" | "A" => {
                    // Move cursor to end; Backspace with Ctrl clears entire field
                    self.cursor_char = self.value.chars().count();
                }
                "backspace" => {
                    if !self.value.is_empty() {
                        self.value.clear();
                        self.cursor_char = 0;
                        changed = true;
                    }
                }
                _ => {}
            }
        } else {
            match ks.key.as_str() {
                "backspace" => {
                    if self.cursor_char > 0 {
                        let end = self.byte_index_for_char(self.cursor_char);
                        let start = self.byte_index_for_char(self.cursor_char - 1);
                        self.value.replace_range(start..end, "");
                        self.cursor_char -= 1;
                        changed = true;
                    }
                }
                "delete" => {
                    let count = self.value.chars().count();
                    if self.cursor_char < count {
                        let start = self.byte_index_for_char(self.cursor_char);
                        let end = self.byte_index_for_char(self.cursor_char + 1);
                        self.value.replace_range(start..end, "");
                        changed = true;
                    }
                }
                "left" => {
                    self.cursor_char = self.cursor_char.saturating_sub(1);
                }
                "right" => {
                    let count = self.value.chars().count();
                    if self.cursor_char < count {
                        self.cursor_char += 1;
                    }
                }
                "home" => self.cursor_char = 0,
                "end" => self.cursor_char = self.value.chars().count(),
                "enter" => {
                    if self.multiline && ks.modifiers.shift {
                        self.insert_str("\n");
                        changed = true;
                    } else if let Some(cb) = &self.on_submit {
                        let val = self.value.clone();
                        cb(&val, window, cx);
                    }
                }
                "space" => {
                    self.insert_str(" ");
                    changed = true;
                }
                _ => {
                    if let Some(ch) = ks.key_char.as_deref() {
                        if !ch.chars().any(|c| c.is_control()) {
                            self.insert_str(ch);
                            changed = true;
                        }
                    } else if ks.key.chars().count() == 1 {
                        let c = ks.key.chars().next().unwrap();
                        if !c.is_control() {
                            let s = if ks.modifiers.shift {
                                c.to_uppercase().to_string()
                            } else {
                                c.to_string()
                            };
                            self.insert_str(&s);
                            changed = true;
                        }
                    }
                }
            }
        }

        if changed {
            if let Some(cb) = &self.on_change {
                let val = self.value.clone();
                cb(&val, window, cx);
            }
        }
        cx.notify();
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let border_col = if is_focused {
            theme::accent()
        } else {
            theme::border()
        };

        let display_text = if self.value.is_empty() {
            None
        } else if is_focused {
            let byte_idx = self.byte_index_for_char(self.cursor_char);
            let mut with_caret = String::with_capacity(self.value.len() + 1);
            with_caret.push_str(&self.value[..byte_idx]);
            with_caret.push('|');
            with_caret.push_str(&self.value[byte_idx..]);
            Some(with_caret)
        } else {
            Some(self.value.clone())
        };

        let focus_handle = self.focus_handle.clone();
        let is_multiline = self.multiline;
        div()
            .id("text-input")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                window.focus(&focus_handle, cx);
            })
            .flex()
            .when(is_multiline, |el| el.items_start().py(px(8.0)).h(self.min_height).overflow_y_scroll())
            .when(!is_multiline, |el| el.items_center().py(px(6.0)).min_h(self.min_height).overflow_hidden())
            .w_full()
            .min_w_0()
            .px(px(10.0))
            .bg(theme::card_bg())
            .border_1()
            .border_color(border_col)
            .rounded(px(8.0))
            .cursor_text()
            .text_xs()
            .child(match display_text {
                Some(txt) => div()
                    .w_full()
                    .min_w_0()
                    .text_color(theme::text())
                    .when(is_multiline, |el| el.font_family(theme::MONO_FONT))
                    .child(txt),
                None => div()
                    .w_full()
                    .min_w_0()
                    .text_color(theme::muted())
                    .child(if is_focused {
                        SharedString::from("|")
                    } else {
                        self.placeholder.clone()
                    }),
            })
    }
}
