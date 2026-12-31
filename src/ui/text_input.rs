use gpui::{
    ClipboardItem, Context, FocusHandle, Focusable, HighlightStyle, KeyDownEvent, Pixels, Render,
    ScrollHandle, SharedString, StyledText, Window, canvas, div, fill, prelude::*, px, size,
};

use crate::ui::theme;

mod buffer;
#[cfg(test)]
mod scroll_tests;
use buffer::{Buffer, Direction};

type InputCallback = Box<dyn Fn(&str, &mut Window, &mut gpui::App)>;

/// GPUI input with a selection and a caret measured from the rendered text.
pub struct TextInput {
    focus_handle: FocusHandle,
    buffer: Buffer,
    scroll: ScrollHandle,
    reveal_caret: bool,
    placeholder: SharedString,
    multiline: bool,
    min_height: Pixels,
    on_change: Option<InputCallback>,
    on_submit: Option<InputCallback>,
}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            buffer: Buffer::default(),
            scroll: ScrollHandle::new(),
            reveal_caret: false,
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
        self.buffer.text()
    }

    pub fn set_value(&mut self, text: impl AsRef<str>, cx: &mut Context<Self>) {
        self.buffer.clear();
        self.buffer.insert(text.as_ref(), self.multiline);
        self.reveal_caret = true;
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.buffer.clear();
        self.scroll.set_offset(Default::default());
        cx.notify();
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
                let selected = self.buffer.selected_text();
                if !selected.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
                    if ks.key.eq_ignore_ascii_case("x") {
                        changed = self.buffer.delete(Direction::Left, false);
                    }
                }
            }
            "a" | "A" if ctrl => self.buffer.select_all(),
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
        if changed && let Some(cb) = &self.on_change {
            cb(self.value(), window, cx);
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

        let empty = self.value().is_empty();
        let mut text = StyledText::new(if empty {
            self.placeholder.clone()
        } else {
            SharedString::from(self.value().to_owned())
        });
        let selection = self.buffer.selection();
        if is_focused && !selection.is_empty() {
            text = text.with_highlights([(
                selection,
                HighlightStyle {
                    background_color: Some(theme::accent_hsla()),
                    color: Some(theme::card_bg().into()),
                    ..Default::default()
                },
            )]);
        }

        let layout = text.layout().clone();
        let hit_test = layout.clone();
        let caret = self.buffer.caret();
        let reveal = std::mem::take(&mut self.reveal_caret);
        let scroll = self.scroll.clone();

        div()
            .id("text-input")
            .track_focus(&self.focus_handle)
            .track_scroll(&scroll)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |input, ev: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&input.focus_handle, cx);
                    let index = hit_test
                        .index_for_position(ev.position)
                        .unwrap_or_else(|i| i);
                    input.buffer.set_caret(index, ev.modifiers.shift);
                    input.reveal_caret = true;
                    cx.notify();
                }),
            )
            .flex()
            .when(self.multiline, |el| {
                el.items_start()
                    .py(px(8.0))
                    .h(self.min_height)
                    .overflow_y_scroll()
            })
            .when(!self.multiline, |el| {
                el.items_center()
                    .py(px(6.0))
                    .min_h(self.min_height)
                    .overflow_x_scroll()
                    // A vertical wheel must not pan a single-line field sideways.
                    .restrict_scroll_to_axis()
            })
            .w_full()
            .min_w_0()
            .px(px(10.0))
            .bg(theme::card_bg())
            .border_1()
            .border_color(border_col)
            .rounded(px(8.0))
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
            .when(is_focused, |el| {
                el.child(
                    canvas(
                        |_, _, _| (),
                        move |_, _, window, _| {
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
                )
            })
    }
}
