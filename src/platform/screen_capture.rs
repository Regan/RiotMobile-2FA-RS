//! Sub-millisecond Win32 GDI `BitBlt` screen region capture + pure-Rust `rqrr` QR decoder.

use anyhow::{Result, anyhow};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SRCCOPY, SelectObject,
};

/// Captures a rectangular desktop region `(x, y, width, height)` in physical screen pixels
/// and converts it directly into an 8-bit grayscale luminance buffer.
pub fn capture_region_luma(x: i32, y: i32, width: i32, height: i32) -> Result<Vec<u8>> {
    if width <= 0 || height <= 0 {
        return Err(anyhow!("invalid capture dimensions {width}x{height}"));
    }

    unsafe {
        let hdc_screen = GetDC(None);
        if hdc_screen.is_invalid() {
            return Err(anyhow!("GetDC(NULL) failed"));
        }
        let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
        if hdc_mem.is_invalid() {
            ReleaseDC(None, hdc_screen);
            return Err(anyhow!("CreateCompatibleDC failed"));
        }
        let hbm = CreateCompatibleBitmap(hdc_screen, width, height);
        if hbm.is_invalid() {
            let _ = DeleteDC(hdc_mem);
            ReleaseDC(None, hdc_screen);
            return Err(anyhow!("CreateCompatibleBitmap failed"));
        }

        let old_obj = SelectObject(hdc_mem, hbm.into());
        let blt_ok = BitBlt(
            hdc_mem,
            0,
            0,
            width,
            height,
            Some(hdc_screen),
            x,
            y,
            SRCCOPY,
        )
        .is_ok();

        let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let lines = if blt_ok {
            GetDIBits(
                hdc_mem,
                hbm,
                0,
                height as u32,
                Some(bgra.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        SelectObject(hdc_mem, old_obj);
        let _ = DeleteObject(hbm.into());
        let _ = DeleteDC(hdc_mem);
        ReleaseDC(None, hdc_screen);

        if !blt_ok || lines == 0 {
            return Err(anyhow!("BitBlt / GetDIBits capture failed"));
        }

        // Convert BGRA to luma8 using integer Rec.601 weights
        let mut luma = Vec::with_capacity((width as usize) * (height as usize));
        for px in bgra.chunks_exact(4) {
            let b = px[0] as u32;
            let g = px[1] as u32;
            let r = px[2] as u32;
            let y_val = ((77 * r + 150 * g + 29 * b) >> 8) as u8;
            luma.push(y_val);
        }
        Ok(luma)
    }
}

/// Attempts to decode a QR code from an 8-bit grayscale image using pure-Rust `rqrr`.
/// Retries with inverted luminance so light-on-dark QR displays also decode reliably.
pub fn decode_qr_from_luma(luma: &[u8], width: usize, height: usize) -> Option<String> {
    if let Some(found) = try_decode_rqrr(luma, width, height) {
        return Some(found);
    }
    let inverted: Vec<u8> = luma.iter().map(|&v| 255u8.wrapping_sub(v)).collect();
    try_decode_rqrr(&inverted, width, height)
}

fn try_decode_rqrr(luma: &[u8], width: usize, height: usize) -> Option<String> {
    let mut prepared =
        rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| luma[y * width + x]);
    for grid in prepared.detect_grids() {
        if let Ok((_meta, content)) = grid.decode() {
            if !content.trim().is_empty() {
                return Some(content);
            }
        }
    }
    None
}
