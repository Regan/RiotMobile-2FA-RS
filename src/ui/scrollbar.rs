use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    CursorStyle, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Point,
    ScrollHandle, Window, canvas, div, fill, prelude::*, px, rgb,
};

use crate::ui::theme;

const MIN_THUMB_HEIGHT: f32 = 28.0;

struct Thumb {
    height: f32,
    travel: f32,
}

impl Thumb {
    fn layout(track: f32, viewport: f32, overflow: f32) -> Option<Self> {
        if !track.is_finite() || !overflow.is_finite() || track <= 4.0 || overflow <= 1.0 {
            return None;
        }
        let viewport = if viewport.is_finite() && viewport > 1.0 {
            viewport
        } else {
            track
        };
        let height = (track * (viewport / (viewport + overflow)))
            .max(MIN_THUMB_HEIGHT)
            .min(track);
        Some(Self {
            height,
            travel: track - height,
        })
    }

    /// Preserve the point where the thumb was grabbed. Only a track click recenters it.
    fn grip(&self, y: f32, fraction: f32) -> f32 {
        let offset = y - fraction * self.travel;
        if (0.0..=self.height).contains(&offset) {
            offset
        } else {
            self.height * 0.5
        }
    }

    fn fraction_at(&self, y: f32, grip: f32) -> Option<f32> {
        (self.travel > 0.0 && y.is_finite()).then(|| ((y - grip) / self.travel).clamp(0.0, 1.0))
    }
}

/// Persistent handle + interaction state for a visible GPUI vertical scrollbar.
#[derive(Clone)]
pub struct ScrollbarState {
    pub handle: ScrollHandle,
    grip: Rc<Cell<Option<f32>>>,
    hovered: Rc<Cell<bool>>,
    track_bounds: Rc<Cell<(f32, f32)>>,
}

impl Default for ScrollbarState {
    fn default() -> Self {
        Self::new()
    }
}

impl ScrollbarState {
    pub fn new() -> Self {
        Self {
            handle: ScrollHandle::new(),
            grip: Rc::new(Cell::new(None)),
            hovered: Rc::new(Cell::new(false)),
            track_bounds: Rc::new(Cell::new((0.0, 0.0))),
        }
    }

    pub(super) fn is_dragging(&self) -> bool {
        self.grip.get().is_some()
    }

    pub(super) fn cancel_drag(&self) {
        self.grip.set(None);
    }

    fn scroll_to_mouse_y(&self, mouse_y: f32, window: &mut Window) {
        let max_y: f32 = self.handle.max_offset().y.into();
        let (top_y, track_h) = self.track_bounds.get();
        let view_h: f32 = self.handle.bounds().size.height.into();
        let Some(thumb) = Thumb::layout(track_h, view_h, max_y) else {
            self.cancel_drag();
            return;
        };
        let current = self.handle.offset();
        let y = mouse_y - top_y;
        let grip = self
            .grip
            .get()
            .unwrap_or_else(|| thumb.grip(y, (-f32::from(current.y) / max_y).clamp(0.0, 1.0)));
        let Some(frac) = thumb.fraction_at(y, grip) else {
            return;
        };
        let started = self.grip.replace(Some(grip)).is_none();
        let next_y = px(-(frac * max_y));
        if current.y != next_y {
            self.handle.set_offset(Point::new(current.x, next_y));
        }
        if started || current.y != next_y {
            window.refresh();
        }
    }

    // GPUI's element listeners only run over the track. Register on the window
    // every frame so even a fast drag and release between two paints is handled.
    fn listen_for_drag(&self, window: &mut Window) {
        let moving = self.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
            if !phase.capture() || !moving.is_dragging() {
                return;
            }
            if ev.dragging() {
                moving.scroll_to_mouse_y(ev.position.y.into(), window);
                cx.stop_propagation();
            } else {
                // Recover if the window lost mouse capture before the button came up.
                moving.cancel_drag();
                window.refresh();
            }
        });
        let released = self.clone();
        window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, _| {
            if phase.capture() && ev.button == MouseButton::Left && released.is_dragging() {
                released.scroll_to_mouse_y(ev.position.y.into(), window);
                released.cancel_drag();
                window.refresh();
            }
        });
    }
}

/// Renders a crisp, clearly visible, interactive vertical scrollbar bound to `state`.
/// Automatically appears whenever the scroll container overflows (`max_offset.y > 1.0`).
/// Supports clicking the track, dragging the thumb, and mouse-wheel sync.
pub fn vertical_scrollbar(id: &'static str, state: &ScrollbarState) -> impl IntoElement {
    let max_y: f32 = state.handle.max_offset().y.into();
    let visible = max_y > 1.0;
    if !visible {
        state.cancel_drag();
    }

    let st_down = state.clone();
    let st_hover = state.clone();
    let st_pre = state.clone();
    let st_paint = state.clone();

    div()
        .id(id)
        .w(px(10.0))
        .h_full()
        .flex_none()
        .py(px(3.0))
        .px(px(2.0))
        .when(visible, |el| {
            el.cursor_pointer()
                .on_hover(move |hovered, window, _| {
                    st_hover.hovered.set(*hovered);
                    window.refresh();
                })
                .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    st_down.cancel_drag();
                    st_down.scroll_to_mouse_y(ev.position.y.into(), window);
                })
                .child(
                    canvas(
                        move |bounds, _, _| {
                            let top_y: f32 = bounds.origin.y.into();
                            let h: f32 = bounds.size.height.into();
                            st_pre.track_bounds.set((top_y, h));
                        },
                        move |bounds, _, window, _| {
                            let max_y: f32 = st_paint.handle.max_offset().y.into();
                            let track_h: f32 = bounds.size.height.into();
                            let view_h: f32 = st_paint.handle.bounds().size.height.into();
                            let Some(thumb) = Thumb::layout(track_h, view_h, max_y) else {
                                st_paint.cancel_drag();
                                return;
                            };
                            if thumb.travel <= 0.0 {
                                st_paint.cancel_drag();
                            }
                            st_paint.listen_for_drag(window);
                            if st_paint.is_dragging() {
                                window.set_window_cursor_style(CursorStyle::PointingHand);
                            }
                            let off_y: f32 = st_paint.handle.offset().y.into();
                            let frac = (-off_y / max_y).clamp(0.0, 1.0);
                            let thumb_top = frac * thumb.travel;

                            // Track pill
                            window.paint_quad(fill(bounds, theme::card_bg()).corner_radii(px(3.0)));

                            // Visible thumb pill (brightens to cyan on hover/drag)
                            let thumb_color = if st_paint.is_dragging() || st_paint.hovered.get() {
                                theme::accent()
                            } else {
                                rgb(0x4a5578)
                            };
                            let thumb_bounds = gpui::Bounds::new(
                                Point::new(bounds.origin.x, bounds.origin.y + px(thumb_top)),
                                gpui::size(bounds.size.width, px(thumb.height)),
                            );
                            window
                                .paint_quad(fill(thumb_bounds, thumb_color).corner_radii(px(3.0)));
                        },
                    )
                    .size_full(),
                )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_tracks_never_overflow_or_divide_by_zero() {
        for track in [0.0, 4.0, f32::NAN] {
            assert!(Thumb::layout(track, 80.0, 100.0).is_none());
        }
        for track in [5.0, 20.0, 28.0] {
            let thumb = Thumb::layout(track, 0.0, 100.0).unwrap();
            assert_eq!(thumb.height, track);
            assert_eq!(thumb.fraction_at(10.0, 0.0), None);
        }
    }

    #[test]
    fn dragging_matches_the_drawn_thumb_and_clamps_at_both_ends() {
        assert!(Thumb::layout(100.0, 80.0, 0.0).is_none());
        let thumb = Thumb::layout(100.0, 80.0, 120.0).unwrap();
        assert_eq!(thumb.height, 40.0);
        let grip = thumb.grip(50.0, 0.0);
        assert_eq!(grip, 20.0);
        assert_eq!(thumb.fraction_at(-1.0, grip), Some(0.0));
        assert_eq!(thumb.fraction_at(50.0, grip), Some(0.5));
        assert_eq!(thumb.fraction_at(101.0, grip), Some(1.0));
        let tiny = Thumb::layout(29.0, 20.0, 600.0).unwrap();
        assert_eq!(tiny.travel, 1.0);
        assert_eq!(tiny.fraction_at(14.5, 14.0), Some(0.5));
    }

    #[test]
    fn dragging_from_either_edge_preserves_grip_and_subpixel_motion() {
        let thumb = Thumb::layout(100.0, 80.0, 120.0).unwrap();
        for y in [30.0, 31.0, 69.0, 70.0] {
            let grip = thumb.grip(y, 0.5);
            assert_eq!(thumb.fraction_at(y, grip), Some(0.5));
            assert_eq!(thumb.fraction_at(y + 0.5, grip), Some(30.5 / 60.0));
            assert_eq!(thumb.fraction_at(y - 15.0, grip), Some(0.25));
            assert_eq!(thumb.fraction_at(y + 15.0, grip), Some(0.75));
        }
    }
}
