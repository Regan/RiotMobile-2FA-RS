use gpui::{
    ClipboardItem, Context, FocusHandle, Focusable, HighlightStyle, KeyDownEvent, MouseButton,
    MouseMoveEvent, MouseUpEvent, Pixels, Render, ScrollHandle, SharedString, StyledText,
    TextLayout, Window, canvas, div, fill, prelude::*, px, size,
};

use crate::ui::tooltip::icon_button;
use crate::ui::{icons, theme};

mod buffer;
#[cfg(test)]
mod scroll_tests;
use buffer::{Buffer, Direction};

type InputCallback = Box<dyn Fn(&str, &mut Window, &mut gpui::App)>;
type SecretCopy = Box<dyn Fn(&str, &mut gpui::App) -> bool>;

const MASK_BULLET: &str = "•";

/// GPUI input with a selection and a caret measured from the rendered text.
pub struct TextInput {
    focus_handle: FocusHandle,
    buffer: Buffer,
    scroll: ScrollHandle,
    reveal_caret: bool,
    selecting: bool,
    last_layout: Option<TextLayout>,
    placeholder: SharedString,
    search: bool,
    masked: bool,
    mask_revealed: bool,
    multiline: bool,
    min_height: Pixels,
    on_change: Option<InputCallback>,
    on_submit: Option<InputCallback>,
    secret_copy: Option<SecretCopy>,
}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            buffer: Buffer::default(),
            scroll: ScrollHandle::new(),
            reveal_caret: false,
            selecting: false,
            last_layout: None,
            placeholder: placeholder.into(),
            search: false,
            masked: false,
            mask_revealed: false,
            multiline: false,
            min_height: px(32.0),
            on_change: None,
            on_submit: None,
            secret_copy: None,
        }
    }

    pub(super) fn search(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            search: true,
            ..Self::new(placeholder, cx)
        }
    }

    pub fn masked(mut self) -> Self {
        self.masked = true;
        self
    }

    pub(super) fn with_secret_copy(
        mut self,
        copy: impl Fn(&str, &mut gpui::App) -> bool + 'static,
    ) -> Self {
        self.secret_copy = Some(Box::new(copy));
        self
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
        self.buffer.text()
    }

    pub fn set_value(&mut self, text: impl AsRef<str>, cx: &mut Context<Self>) {
        self.buffer.clear();
        self.buffer.insert(text.as_ref(), self.multiline);
        self.buffer.reset_history();
        self.reveal_caret = true;
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.buffer.clear();
        self.scroll.set_offset(Default::default());
        cx.notify();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.buffer.select_all();
        self.reveal_caret = true;
        cx.notify();
    }

    fn is_concealed(&self) -> bool {
        self.masked && !self.mask_revealed
    }

    fn position_to_byte_index(&self, layout: &TextLayout, position: gpui::Point<Pixels>) -> usize {
        if self.value().is_empty() {
            return 0;
        }
        let sample = if !self.multiline {
            let bounds = self.scroll.bounds();
            if bounds.size.height > px(0.0) {
                gpui::point(position.x, bounds.center().y)
            } else {
                position
            }
        } else {
            position
        };
        let display_idx = layout.index_for_position(sample).unwrap_or_else(|i| i);
        if self.is_concealed() {
            self.buffer
                .grapheme_index_to_byte(display_idx / MASK_BULLET.len())
        } else {
            display_idx
        }
    }

    // Register window-level listeners during paint so fast click-drags and drags that
    // drift outside the input bounds stay responsive until mouse release.
    fn register_drag_listeners(weak: gpui::WeakEntity<Self>, window: &mut Window) {
        let weak_move = weak.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
            if !phase.capture() {
                return;
            }
            let _ = weak_move.update(cx, |input, cx| {
                if !input.selecting {
                    return;
                }
                if ev.pressed_button != Some(MouseButton::Left) {
                    input.selecting = false;
                    return;
                }
                if let Some(layout) = input.last_layout.clone() {
                    let byte_idx = input.position_to_byte_index(&layout, ev.position);
                    if byte_idx != input.buffer.caret() {
                        input.buffer.set_caret(byte_idx, true);
                        input.reveal_caret = true;
                        cx.notify();
                    }
                }
            });
        });
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
            if !phase.capture() {
                return;
            }
            let _ = weak.update(cx, |input, _| {
                input.selecting = false;
            });
        });
    }

    fn toggle_mask_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let label = if self.mask_revealed { "Hide" } else { "Show" };
        div()
            .id("toggle-mask")
            .flex_none()
            .px(px(6.0))
            .py(px(2.0))
            .mr(px(4.0))
            .rounded(px(4.0))
            .text_size(px(10.0))
            .text_color(theme::subtext())
            .cursor_pointer()
            .hover(|s| s.bg(theme::btn_hover()).text_color(theme::text()))
            .on_click(cx.listener(|input, _, window, cx| {
                input.mask_revealed = !input.mask_revealed;
                input.reveal_caret = true;
                window.focus(&input.focus_handle, cx);
                cx.notify();
            }))
            .child(label)
    }

    fn notify_change(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cb) = &self.on_change {
            cb(self.value(), window, cx);
        }
    }

    fn clear_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        icon_button("clear-search", "Clear search")
            .flex_none()
            .size(px(24.0))
            .mr(px(4.0))
            .text_color(theme::subtext())
            .hover(|s| s.bg(theme::btn_hover()).text_color(theme::text()))
            .on_click(cx.listener(|input, _, window, cx| {
                input.clear(cx);
                input.notify_change(window, cx);
                window.focus(&input.focus_handle, cx);
            }))
            .child(icons::close())
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        let shift = ks.modifiers.shift;
        let mut changed = false;
        match ks.key.as_str() {
            "v" | "V" if ctrl => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let text = zeroize::Zeroizing::new(text);
                    changed = self.buffer.insert(&text, self.multiline);
                }
            }
            "c" | "C" | "x" | "X" if ctrl => {
                if !self.is_concealed() {
                    let selected = self.buffer.selected_text();
                    if !selected.is_empty() {
                        let copied = if let Some(copy) = &self.secret_copy {
                            copy(selected, cx)
                        } else if self.masked {
                            false
                        } else {
                            cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
                            true
                        };
                        if copied && ks.key.eq_ignore_ascii_case("x") {
                            changed = self.buffer.delete(Direction::Left, false);
                        }
                    }
                }
            }
            "a" | "A" if ctrl => self.buffer.select_all(),
            "z" | "Z" if ctrl && shift => changed = self.buffer.redo(),
            "z" | "Z" if ctrl => changed = self.buffer.undo(),
            "y" | "Y" if ctrl => changed = self.buffer.redo(),
            "escape" => return,
            "backspace" => changed = self.buffer.delete(Direction::Left, ctrl),
            "delete" => changed = self.buffer.delete(Direction::Right, ctrl),
            "left" => self.buffer.move_by(Direction::Left, shift, ctrl),
            "right" => self.buffer.move_by(Direction::Right, shift, ctrl),
            "home" => self.buffer.set_caret(0, shift),
            "end" => self.buffer.set_caret(self.value().len(), shift),
            _ if ctrl => return,
            "enter" if self.multiline && shift => changed = self.buffer.insert("\n", true),
            "enter" => {
                if let Some(cb) = &self.on_submit {
                    cb(self.value(), window, cx);
                }
            }
            "space" => changed = self.buffer.insert(" ", self.multiline),
            _ => {
                if let Some(ch) = ks
                    .key_char
                    .as_deref()
                    .filter(|s| !s.chars().any(char::is_control))
                {
                    changed = self.buffer.insert(ch, self.multiline);
                } else if ks.key.chars().count() == 1 && !ks.key.chars().any(char::is_control) {
                    let text = if shift {
                        ks.key.to_uppercase()
                    } else {
                        ks.key.to_string()
                    };
                    changed = self.buffer.insert(&text, self.multiline);
                } else {
                    return;
                }
            }
        }

        cx.stop_propagation();
        self.reveal_caret = true;
        if changed {
            self.notify_change(window, cx);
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
        if !is_focused {
            self.selecting = false;
        }
        let border_col = if is_focused {
            theme::accent()
        } else {
            theme::border()
        };

        let empty = self.value().is_empty();
        let concealed = self.is_concealed();
        let mut text = StyledText::new(if empty {
            self.placeholder.clone()
        } else if concealed {
            SharedString::from(MASK_BULLET.repeat(self.buffer.grapheme_count()))
        } else {
            SharedString::from(self.value().to_owned())
        });
        let raw_selection = self.buffer.selection();
        let display_selection = if concealed {
            let start = self.buffer.byte_to_grapheme_index(raw_selection.start) * MASK_BULLET.len();
            let end = self.buffer.byte_to_grapheme_index(raw_selection.end) * MASK_BULLET.len();
            start..end
        } else {
            raw_selection
        };
        if is_focused && !display_selection.is_empty() {
            text = text.with_highlights([(
                display_selection,
                HighlightStyle {
                    background_color: Some(theme::accent_hsla()),
                    color: Some(theme::card_bg().into()),
                    ..Default::default()
                },
            )]);
        }

        let layout = text.layout().clone();
        self.last_layout = Some(layout.clone());
        let hit_test = layout.clone();
        let caret = if concealed {
            self.buffer.byte_to_grapheme_index(self.buffer.caret()) * MASK_BULLET.len()
        } else {
            self.buffer.caret()
        };
        let reveal = std::mem::take(&mut self.reveal_caret);
        let weak_self = cx.entity().downgrade();
        let scroll = self.scroll.clone();

        // Only the text viewport scrolls. The clear button stays in the field frame.
        let content = div()
            .id("text-viewport")
            .track_scroll(&scroll)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |input, ev: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&input.focus_handle, cx);
                    let byte_idx = input.position_to_byte_index(&hit_test, ev.position);
                    if ev.click_count >= 2 {
                        input.buffer.select_all();
                        input.selecting = false;
                    } else {
                        input.buffer.set_caret(byte_idx, ev.modifiers.shift);
                        input.selecting = true;
                    }
                    input.reveal_caret = true;
                    cx.notify();
                }),
            )
            .flex()
            .when(self.multiline, |el| {
                el.items_start().py(px(8.0)).overflow_y_scroll()
            })
            .when(!self.multiline, |el| {
                el.items_center()
                    .py(px(6.0))
                    .overflow_x_scroll()
                    // A vertical wheel must not pan a single-line field sideways.
                    .restrict_scroll_to_axis()
            })
            .flex_1()
            .min_w_0()
            .px(px(10.0))
            .cursor_text()
            .text_xs()
            .child(
                div()
                    .when(self.multiline, |el| {
                        el.w_full().min_w_0().font_family(theme::MONO_FONT)
                    })
                    .when(!self.multiline, |el| {
                        el.flex_none().whitespace_nowrap().pr(px(2.0))
                    })
                    .text_color(if empty { theme::muted() } else { theme::text() })
                    .child(text),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        Self::register_drag_listeners(weak_self.clone(), window);
                        if !is_focused {
                            return;
                        }
                        let Some(pos) = layout.position_for_index(caret) else {
                            return;
                        };
                        let height = layout.line_height();
                        window.paint_quad(fill(
                            gpui::Bounds::new(pos, size(px(1.5), height)),
                            theme::accent(),
                        ));
                        if reveal {
                            let view = scroll.bounds();
                            let mut offset = scroll.offset();
                            if pos.x < view.left() {
                                offset.x += view.left() - pos.x;
                            } else if pos.x + px(2.0) > view.right() {
                                offset.x -= pos.x + px(2.0) - view.right();
                            }
                            if pos.y < view.top() {
                                offset.y += view.top() - pos.y;
                            } else if pos.y + height > view.bottom() {
                                offset.y -= pos.y + height - view.bottom();
                            }
                            if offset != scroll.offset() {
                                scroll.set_offset(offset);
                                window.request_animation_frame();
                            }
                        }
                    },
                )
                // The caret paints at the text layout position. A full-size
                // overlay also counts as scrollable content inside the padding.
                .absolute()
                .size(px(0.0)),
            );

        div()
            .id("text-input")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .when(self.search, |el| {
                el.on_mouse_down_out(cx.listener(|input, _, window, cx| {
                    if input.focus_handle.is_focused(window) {
                        window.blur(cx);
                    }
                }))
            })
            .flex()
            .w_full()
            .min_w_0()
            .when(self.multiline, |el| el.h(self.min_height))
            .when(!self.multiline, |el| el.min_h(self.min_height))
            .bg(theme::card_bg())
            .border_1()
            .border_color(border_col)
            .rounded(px(8.0))
            .child(content)
            .when(self.search && !empty, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .flex_none()
                        .child(self.clear_button(cx)),
                )
            })
            .when(self.masked && !empty, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .flex_none()
                        .child(self.toggle_mask_button(cx)),
                )
            })
    }
}
