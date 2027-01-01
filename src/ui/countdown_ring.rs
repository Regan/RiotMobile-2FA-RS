use std::f32::consts::{FRAC_PI_2, TAU};

use gpui::{IntoElement, PathBuilder, canvas, div, point, prelude::*, px};

use crate::ui::theme;
use crate::ui::tooltip::tooltip;

/// Renders a crisp 32x32 GPU-painted circular TOTP countdown ring with centered seconds.
/// Shifts from cyan (`#5ce1e6`) to red (`#f06c75`) in the final 5 seconds.
pub fn countdown_ring(index: usize, remaining_frac: f32, remaining_secs: u64) -> impl IntoElement {
    let frac = remaining_frac.clamp(0.0, 1.0);
    let urgent = remaining_secs <= 5;
    let stroke_color = if urgent {
        theme::danger_hsla()
    } else {
        theme::accent_hsla()
    };
    let text_color = if urgent {
        theme::danger()
    } else {
        theme::accent()
    };
    let track_color = theme::bar_track_hsla();

    div()
        .id(("code-countdown", index))
        .tooltip(tooltip("Seconds until the next code"))
        .relative()
        .w(px(32.0))
        .h(px(32.0))
        .flex_none()
        .child(
            canvas(
                move |_, _, _| {},
                move |bounds, _, window, _| {
                    let cx = bounds.origin.x + bounds.size.width / 2.0;
                    let cy = bounds.origin.y + bounds.size.height / 2.0;
                    let r = (bounds.size.width.min(bounds.size.height) / 2.0) - px(2.5);

                    let cx_f: f32 = cx.into();
                    let cy_f: f32 = cy.into();
                    let r_f: f32 = r.into();

                    // Full background ring
                    if let Some(track) = build_arc_path(cx_f, cy_f, r_f, 1.0) {
                        window.paint_path(track, track_color);
                    }
                    // Remaining fraction arc
                    if frac > 0.01
                        && let Some(arc) = build_arc_path(cx_f, cy_f, r_f, frac)
                    {
                        window.paint_path(arc, stroke_color);
                    }
                },
            )
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .font_family(theme::MONO_FONT)
                .text_size(px(10.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(text_color)
                .child(format!("{remaining_secs}")),
        )
}

fn build_arc_path(cx: f32, cy: f32, radius: f32, fraction: f32) -> Option<gpui::Path> {
    let steps = ((fraction * 40.0).ceil() as usize).max(2);
    let sweep = TAU * fraction.clamp(0.0, 1.0);
    let mut builder = PathBuilder::stroke(px(2.5));

    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let angle = -FRAC_PI_2 + sweep * t;
        let x = cx + radius * angle.cos();
        let y = cy + radius * angle.sin();
        let pt = point(px(x), px(y));
        if i == 0 {
            builder.move_to(pt);
        } else {
            builder.line_to(pt);
        }
    }

    builder.build().ok()
}
