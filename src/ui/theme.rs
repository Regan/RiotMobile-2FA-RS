use gpui::{Hsla, Rgba, rgb, rgba};

pub const MAIN_WIN_W: f32 = 420.0;
pub const MAIN_WIN_H: f32 = 520.0;

// Tray Companion color palette
pub fn win_bg() -> Rgba {
    rgb(0x0f1117)
}
pub fn title_bg() -> Rgba {
    rgb(0x0c0e13)
}
pub fn card_bg() -> Rgba {
    rgb(0x161923)
}
pub fn card_hover() -> Rgba {
    rgb(0x1c202d)
}
pub fn border() -> Rgba {
    rgb(0x232838)
}
pub fn border_strong() -> Rgba {
    rgb(0x343c54)
}
pub fn text() -> Rgba {
    rgb(0xeef0f6)
}
pub fn subtext() -> Rgba {
    rgb(0x8f98b2)
}
pub fn muted() -> Rgba {
    rgb(0x5e6680)
}
pub fn accent() -> Rgba {
    rgb(0x5ce1e6)
}
pub fn btn_primary_bg() -> Rgba {
    rgb(0x153844)
}
pub fn btn_primary_hover() -> Rgba {
    rgb(0x1c4a5a)
}
pub fn btn_primary_border() -> Rgba {
    rgb(0x245d70)
}
pub fn btn_primary_text() -> Rgba {
    rgb(0xd9fbff)
}
pub fn btn_bg() -> Rgba {
    rgb(0x1a1e2a)
}
pub fn btn_hover() -> Rgba {
    rgb(0x232838)
}
pub fn bar_track() -> Rgba {
    rgb(0x1f2433)
}
pub fn success() -> Rgba {
    rgb(0x52d194)
}
pub fn success_bg() -> Rgba {
    rgb(0x11241a)
}
pub fn success_border() -> Rgba {
    rgb(0x1f4d34)
}
pub fn warn() -> Rgba {
    rgb(0xeab64d)
}
pub fn warn_bg() -> Rgba {
    rgb(0x2b2210)
}
pub fn warn_border() -> Rgba {
    rgb(0x664e1c)
}
pub fn danger() -> Rgba {
    rgb(0xf06c75)
}
pub fn danger_bg() -> Rgba {
    rgb(0x2a1418)
}
pub fn danger_border() -> Rgba {
    rgb(0x5c242b)
}
pub fn toast_bg() -> Rgba {
    rgb(0x122016)
}
pub fn toast_border() -> Rgba {
    rgb(0x234a2e)
}
pub fn toast_text() -> Rgba {
    rgb(0x69d187)
}
pub fn backdrop() -> Rgba {
    rgba(0x05060acc)
}
pub fn scanner_tint() -> Rgba {
    // Keep the viewport tint ultra-light (~5% alpha) so BitBlt sees crisp QR contrast
    // without calling WDA_EXCLUDEFROMCAPTURE (which pauses NVIDIA ShadowPlay).
    rgba(0x0c10180d)
}
pub fn accent_hsla() -> Hsla {
    accent().into()
}
pub fn danger_hsla() -> Hsla {
    danger().into()
}
pub fn bar_track_hsla() -> Hsla {
    bar_track().into()
}

pub const MONO_FONT: &str = "Consolas";

/// Decodes the embedded PNG tray icon into `(rgba_bytes, width, height)` for `gpui-tray`.
pub fn load_embedded_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    const ICON_PNG: &[u8] = include_bytes!("../../assets/icon.png");
    let img = image::load_from_memory(ICON_PNG).ok()?;
    let resized = img.resize_exact(32, 32, image::imageops::FilterType::Lanczos3);
    let rgba = resized.to_rgba8();
    let (w, h) = rgba.dimensions();
    Some((rgba.into_raw(), w, h))
}
