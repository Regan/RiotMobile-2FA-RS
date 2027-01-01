use gpui::{PathBuilder, canvas, div, point, prelude::*, px};

use super::theme;

// Use symmetric geometry so font metrics cannot shift the icons off center.
pub(super) fn close() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let center = bounds.center();
            let r = px(3.5);
            let mut path = PathBuilder::stroke(px(1.3));
            for dy in [r, -r] {
                path.move_to(point(center.x - r, center.y - dy));
                path.line_to(point(center.x + r, center.y + dy));
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, window.text_style().color);
            }
        },
    )
    .size(px(10.0))
    .flex_none()
}

pub(super) fn qr() -> impl IntoElement {
    div()
        .size(px(10.0))
        .flex_none()
        .border_1()
        .border_color(theme::accent())
        .flex()
        .items_center()
        .justify_center()
        .child(div().size(px(4.0)).bg(theme::accent()))
}
