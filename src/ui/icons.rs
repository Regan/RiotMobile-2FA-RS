use gpui::{Bounds, PathBuilder, canvas, div, fill, point, prelude::*, px, size};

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

pub(super) fn drag_grip() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let color = window.text_style().color;
            let diameter = px(3.0);
            for y in [0.0, 5.0, 10.0] {
                for x in [0.0, 5.0] {
                    let origin = bounds.origin + point(px(x), px(y));
                    let dot = Bounds::new(origin, size(diameter, diameter));
                    window.paint_quad(fill(dot, color).corner_radii(diameter / 2.0));
                }
            }
        },
    )
    .w(px(8.0))
    .h(px(13.0))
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
