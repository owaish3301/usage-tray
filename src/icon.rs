//! Tray icon renderer: an anti-aliased ring gauge with the percentage in the middle.

use std::f32::consts::TAU;
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::*;

/// Visual options for the tray icon.
#[derive(Clone, Copy)]
pub struct Look {
    /// 0 = ring + number, 1 = ring only, 2 = badge (filled tile with number)
    pub style: u8,
    /// 0 = classic, 1 = ocean, 2 = minimal
    pub palette: u8,
    pub warn: f32,
    pub crit: f32,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            style: 0,
            palette: 0,
            warn: 70.0,
            crit: 90.0,
        }
    }
}

pub fn palette_rgb(palette: u8) -> [[u8; 3]; 3] {
    match palette {
        1 => [[0x3f, 0xb8, 0xd0], [0x9b, 0x7c, 0xf2], [0xf2, 0x5c, 0x8a]],
        2 => [[0xd8, 0xd8, 0xd8], [0xf0, 0xb4, 0x29], [0xef, 0x5f, 0x5f]],
        _ => [[0x4c, 0xc3, 0x8a], [0xf0, 0xb4, 0x29], [0xef, 0x5f, 0x5f]],
    }
}

fn gauge_color(p: f32, look: &Look, light: bool) -> [f32; 3] {
    let mut pal = palette_rgb(look.palette);
    if look.palette == 2 && light {
        pal[0] = [0x50, 0x50, 0x50];
    }
    let f = |c: [u8; 3]| c.map(|v| v as f32);
    let (ok, warn, crit) = (f(pal[0]), f(pal[1]), f(pal[2]));
    // short blends just below each threshold, flat colors elsewhere
    let stops = [
        (0.0, ok),
        (look.warn - 6.0, ok),
        (look.warn, warn),
        (look.crit - 5.0, warn),
        (look.crit, crit),
    ];
    let p = p.clamp(0.0, 100.0);
    for w in stops.windows(2) {
        let (a, ca) = w[0];
        let (b, cb) = w[1];
        if p <= b {
            let t = if b > a {
                ((p - a) / (b - a)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let t = t * t * (3.0 - 2.0 * t);
            return [0, 1, 2].map(|i| ca[i] + (cb[i] - ca[i]) * t);
        }
    }
    crit
}

/// Renders an RGBA icon of `size`x`size`.
/// `pct` is the 5-hour usage (None = unknown), `light` = light taskbar theme.
pub fn render(size: usize, pct: Option<f32>, light: bool, look: &Look) -> Vec<u8> {
    if look.style == 2 {
        return render_badge(size, pct, light, look);
    }
    let s = size as f32;
    let c = s / 2.0;
    let thick = (s * if look.style == 1 { 0.2 } else { 0.15 }).max(2.0);
    let r_mid = c - thick / 2.0 - s * 0.02;
    let p = pct.unwrap_or(0.0).clamp(0.0, 100.0) / 100.0;
    let arc_end = p * TAU;
    let col = gauge_color(pct.unwrap_or(0.0), look, light);
    let (track_rgb, track_a) = if light {
        ([0.0, 0.0, 0.0], 0.16)
    } else {
        ([255.0, 255.0, 255.0], 0.20)
    };
    let text_rgb: [f32; 3] = if light { [0x1a as f32; 3] } else { [255.0; 3] };

    // cap centers
    let cap = |a: f32| (c + r_mid * a.sin(), c - r_mid * a.cos());
    let (c0x, c0y) = cap(0.0);
    let (c1x, c1y) = cap(arc_end);

    const SS: usize = 4;
    let mut out = vec![0f32; size * size * 4]; // premultiplied rgba, 0..1 alpha
    for y in 0..size {
        for x in 0..size {
            let (mut arc_cov, mut track_cov) = (0.0f32, 0.0f32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = x as f32 + (sx as f32 + 0.5) / SS as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / SS as f32;
                    let (dx, dy) = (px - c, py - c);
                    let in_band = ((dx * dx + dy * dy).sqrt() - r_mid).abs() <= thick / 2.0;
                    let mut ang = dx.atan2(-dy);
                    if ang < 0.0 {
                        ang += TAU;
                    }
                    let near = |cx: f32, cy: f32| {
                        (px - cx).powi(2) + (py - cy).powi(2) <= (thick / 2.0).powi(2)
                    };
                    let on_arc = p > 0.0
                        && ((in_band && ang <= arc_end) || near(c0x, c0y) || near(c1x, c1y));
                    if on_arc {
                        arc_cov += 1.0;
                    } else if in_band {
                        track_cov += 1.0;
                    }
                }
            }
            let n = (SS * SS) as f32;
            let (ac, tc) = (arc_cov / n, track_cov / n * track_a);
            let i = (y * size + x) * 4;
            // track under arc
            for k in 0..3 {
                out[i + k] = track_rgb[k] / 255.0 * tc * (1.0 - ac) + col[k] / 255.0 * ac;
            }
            out[i + 3] = tc * (1.0 - ac) + ac;
        }
    }

    // percentage text
    if look.style == 1 {
        return finish(&out, size);
    }
    let label = match pct {
        None => "–".to_string(),
        Some(v) => format!("{}", v.round().min(100.0) as u32),
    };
    let inner = 2.0 * (r_mid - thick / 2.0);
    let digits = label.chars().count();
    let target_h = (inner * if digits >= 3 { 0.44 } else { 0.56 })
        .round()
        .max(5.0) as i32;
    let max_w = (inner * 0.84) as i32;
    if let Some((mask, mw, mh)) = text_mask(&label, target_h, max_w) {
        let ox = ((size as i32 - mw as i32) as f32 / 2.0).round() as i32;
        let oy = ((size as i32 - mh as i32) as f32 / 2.0).round() as i32;
        for my in 0..mh {
            for mx in 0..mw {
                let a = mask[my * mw + mx];
                if a <= 0.0 {
                    continue;
                }
                let (x, y) = (ox + mx as i32, oy + my as i32);
                if x < 0 || y < 0 || x >= size as i32 || y >= size as i32 {
                    continue;
                }
                let i = (y as usize * size + x as usize) * 4;
                for k in 0..3 {
                    out[i + k] = text_rgb[k] / 255.0 * a + out[i + k] * (1.0 - a);
                }
                out[i + 3] = a + out[i + 3] * (1.0 - a);
            }
        }
    }

    finish(&out, size)
}

/// Un-premultiplies a float RGBA buffer into straight RGBA8.
fn finish(out: &[f32], size: usize) -> Vec<u8> {
    let mut px = vec![0u8; size * size * 4];
    for i in (0..out.len()).step_by(4) {
        let a = out[i + 3];
        if a > 0.0 {
            for k in 0..3 {
                px[i + k] = ((out[i + k] / a) * 255.0).round().clamp(0.0, 255.0) as u8;
            }
            px[i + 3] = (a * 255.0).round() as u8;
        }
    }
    px
}

/// Filled rounded tile in the gauge color with the number in dark text.
fn render_badge(size: usize, pct: Option<f32>, light: bool, look: &Look) -> Vec<u8> {
    let s = size as f32;
    let col = match pct {
        None => [0x88 as f32; 3],
        Some(p) => gauge_color(p, look, light),
    };
    let r = s * 0.26;
    let pad = s * 0.04;
    const SS: usize = 4;
    let mut out = vec![0f32; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let mut cov = 0.0;
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = x as f32 + (sx as f32 + 0.5) / SS as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / SS as f32;
                    let cx = px.clamp(pad + r, s - pad - r);
                    let cy = py.clamp(pad + r, s - pad - r);
                    if px >= pad
                        && px <= s - pad
                        && py >= pad
                        && py <= s - pad
                        && (px - cx).powi(2) + (py - cy).powi(2) <= r * r
                    {
                        cov += 1.0;
                    }
                }
            }
            let a = cov / (SS * SS) as f32;
            let i = (y * size + x) * 4;
            for k in 0..3 {
                out[i + k] = col[k] / 255.0 * a;
            }
            out[i + 3] = a;
        }
    }
    let label = match pct {
        None => "–".to_string(),
        Some(v) => format!("{}", v.round().min(100.0) as u32),
    };
    let digits = label.chars().count();
    let inner = s - 2.0 * pad;
    let target_h = (inner * if digits >= 3 { 0.42 } else { 0.58 })
        .round()
        .max(5.0) as i32;
    let max_w = (inner * 0.86) as i32;
    if let Some((mask, mw, mh)) = text_mask(&label, target_h, max_w) {
        let ox = ((size as i32 - mw as i32) as f32 / 2.0).round() as i32;
        let oy = ((size as i32 - mh as i32) as f32 / 2.0).round() as i32;
        let ink = 0x16 as f32 / 255.0;
        for my in 0..mh {
            for mx in 0..mw {
                let a = mask[my * mw + mx];
                let (x, y) = (ox + mx as i32, oy + my as i32);
                if a <= 0.0 || x < 0 || y < 0 || x >= size as i32 || y >= size as i32 {
                    continue;
                }
                let i = (y as usize * size + x as usize) * 4;
                for k in 0..3 {
                    out[i + k] = ink * a + out[i + k] * (1.0 - a);
                }
                out[i + 3] = a + out[i + 3] * (1.0 - a);
            }
        }
    }
    finish(&out, size)
}

/// Rasterizes `text` with Segoe UI (bold) via GDI and returns a tightly cropped
/// alpha mask whose digit height is about `cap_h` pixels.
fn text_mask(text: &str, cap_h: i32, max_w: i32) -> Option<(Vec<f32>, usize, usize)> {
    // Digit height in Segoe UI is ~0.70 of the em size.
    let mut em = ((cap_h as f32) / 0.70).round() as i32;
    loop {
        let (mask, w, h) = raster(text, em)?;
        if w as i32 <= max_w || em <= 6 {
            return Some((mask, w, h));
        }
        em -= 1;
    }
}

fn raster(text: &str, em: i32) -> Option<(Vec<f32>, usize, usize)> {
    let cw = (em * 3).max(16);
    let ch = (em * 2).max(16);
    let wide: Vec<u16> = text.encode_utf16().collect();
    let face: Vec<u16> = "Segoe UI".encode_utf16().chain(Some(0)).collect();
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        if dc.is_null() {
            return None;
        }
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = cw;
        bi.bmiHeader.biHeight = -ch;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB as _;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if bmp.is_null() || bits.is_null() {
            DeleteDC(dc);
            return None;
        }
        let old_bmp = SelectObject(dc, bmp as _);
        let font = CreateFontW(
            -em,
            0,
            0,
            0,
            FW_BOLD as _,
            0,
            0,
            0,
            DEFAULT_CHARSET as _,
            OUT_DEFAULT_PRECIS as _,
            CLIP_DEFAULT_PRECIS as _,
            ANTIALIASED_QUALITY as _,
            DEFAULT_PITCH as _,
            face.as_ptr(),
        );
        let old_font = SelectObject(dc, font as _);
        SetTextColor(dc, 0x00FF_FFFF);
        SetBkMode(dc, TRANSPARENT as _);
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: cw,
            bottom: ch,
        };
        DrawTextW(
            dc,
            wide.as_ptr(),
            wide.len() as i32,
            &mut rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        GdiFlush();
        let buf = std::slice::from_raw_parts(bits as *const u8, (cw * ch * 4) as usize);
        let alpha: Vec<f32> = (0..(cw * ch) as usize)
            .map(|i| {
                let b = &buf[i * 4..i * 4 + 3];
                (b[0].max(b[1]).max(b[2])) as f32 / 255.0
            })
            .collect();
        SelectObject(dc, old_font);
        SelectObject(dc, old_bmp);
        DeleteObject(font as _);
        DeleteObject(bmp as _);
        DeleteDC(dc);

        // crop to bounding box
        let (cw, ch) = (cw as usize, ch as usize);
        let (mut x0, mut y0, mut x1, mut y1) = (cw, ch, 0, 0);
        for y in 0..ch {
            for x in 0..cw {
                if alpha[y * cw + x] > 0.02 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
            }
        }
        if x1 < x0 {
            return None;
        }
        let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
        let mut m = vec![0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                m[y * w + x] = alpha[(y0 + y) * cw + x0 + x];
            }
        }
        Some((m, w, h))
    }
}

/// Writes a preview sheet (BMP) of icons at several sizes, values and themes.
pub fn dump_preview(path: &str) {
    let sizes = [16usize, 20, 24, 32];
    let vals = [
        None,
        Some(8.0),
        Some(42.0),
        Some(68.0),
        Some(81.0),
        Some(95.0),
        Some(100.0),
    ];
    let zoom = 6usize;
    let cell = 32 * zoom + 12;
    let w = cell * vals.len();
    let h = cell * sizes.len() * 2;
    let mut img = vec![0u8; w * h * 4];
    for (ti, light) in [false, true].into_iter().enumerate() {
        let bg: [u8; 3] = if light {
            [0xee, 0xee, 0xee]
        } else {
            [0x1c, 0x1c, 0x1c]
        };
        for (si, &sz) in sizes.iter().enumerate() {
            for (vi, v) in vals.iter().enumerate() {
                let ic = render(
                    sz,
                    *v,
                    light,
                    &Look {
                        style: (si % 3) as u8,
                        palette: ti as u8 * 1,
                        ..Look::default()
                    },
                );
                let (cx, cy) = (vi * cell, (ti * sizes.len() + si) * cell);
                for y in 0..cell {
                    for x in 0..cell {
                        let i = ((cy + y) * w + cx + x) * 4;
                        img[i..i + 3].copy_from_slice(&bg);
                        img[i + 3] = 255;
                    }
                }
                for y in 0..sz * zoom {
                    for x in 0..sz * zoom {
                        let j = ((y / zoom) * sz + x / zoom) * 4;
                        let a = ic[j + 3] as f32 / 255.0;
                        let i = ((cy + 6 + y) * w + cx + 6 + x) * 4;
                        for k in 0..3 {
                            img[i + k] = (ic[j + k] as f32 * a + bg[k] as f32 * (1.0 - a)) as u8;
                        }
                    }
                }
            }
        }
    }
    // BMP (bottom-up BGRA)
    let mut f = Vec::with_capacity(54 + img.len());
    let size = 54 + img.len() as u32;
    f.extend_from_slice(b"BM");
    f.extend_from_slice(&size.to_le_bytes());
    f.extend_from_slice(&[0; 4]);
    f.extend_from_slice(&54u32.to_le_bytes());
    f.extend_from_slice(&40u32.to_le_bytes());
    f.extend_from_slice(&(w as i32).to_le_bytes());
    f.extend_from_slice(&(h as i32).to_le_bytes());
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&32u16.to_le_bytes());
    f.extend_from_slice(&[0; 24]);
    for y in (0..h).rev() {
        for x in 0..w {
            let i = (y * w + x) * 4;
            f.extend_from_slice(&[img[i + 2], img[i + 1], img[i], 255]);
        }
    }
    let _ = std::fs::write(path, f);
}

/// The app's own icon (Start menu, Installed apps, window title bars):
/// a dark rounded tile with a green-to-amber ring gauge.
pub fn app_icon(size: usize) -> Vec<u8> {
    let s = size as f32;
    let c = s / 2.0;
    let r_tile = s * 0.22;
    let pad = s * 0.03;
    let thick = s * 0.13;
    let r_mid = s * 0.30;
    let arc_end = 0.72 * TAU;
    let ok = [0x4c as f32, 0xc3 as f32, 0x8a as f32];
    let warn = [0xf0 as f32, 0xb4 as f32, 0x29 as f32];
    let cap = |a: f32| (c + r_mid * a.sin(), c - r_mid * a.cos());
    let (c0x, c0y) = cap(0.0);
    let (c1x, c1y) = cap(arc_end);
    const SS: usize = 4;
    let mut out = vec![0f32; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let (mut tile, mut arc, mut track) = (0.0f32, 0.0f32, 0.0f32);
            let mut arc_t = 0.0f32;
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = x as f32 + (sx as f32 + 0.5) / SS as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / SS as f32;
                    let cx = px.clamp(pad + r_tile, s - pad - r_tile);
                    let cy = py.clamp(pad + r_tile, s - pad - r_tile);
                    let in_tile = px >= pad
                        && px <= s - pad
                        && py >= pad
                        && py <= s - pad
                        && (px - cx).powi(2) + (py - cy).powi(2) <= r_tile * r_tile;
                    if !in_tile {
                        continue;
                    }
                    tile += 1.0;
                    let (dx, dy) = (px - c, py - c);
                    let in_band = ((dx * dx + dy * dy).sqrt() - r_mid).abs() <= thick / 2.0;
                    let mut ang = dx.atan2(-dy);
                    if ang < 0.0 {
                        ang += TAU;
                    }
                    let near = |qx: f32, qy: f32| {
                        (px - qx).powi(2) + (py - qy).powi(2) <= (thick / 2.0).powi(2)
                    };
                    if (in_band && ang <= arc_end) || near(c0x, c0y) || near(c1x, c1y) {
                        arc += 1.0;
                        // the start cap sits just left of the top (angle near 2π): keep it at the start color
                        arc_t += if ang > arc_end {
                            if ang > TAU - 1.0 { 0.0 } else { 1.0 }
                        } else {
                            ang / arc_end
                        };
                    } else if in_band {
                        track += 1.0;
                    }
                }
            }
            let n = (SS * SS) as f32;
            let (ta, aa, tr) = (tile / n, arc / n, track / n);
            if ta <= 0.0 {
                continue;
            }
            let t = if arc > 0.0 { arc_t / arc } else { 0.0 };
            let t = t * t * (3.0 - 2.0 * t);
            let ac = [0, 1, 2].map(|i| ok[i] + (warn[i] - ok[i]) * t);
            // tile background, a subtle vertical gradient
            let g = 0x2a as f32 - 10.0 * (y as f32 / s);
            let bg = [g, g, g + 3.0];
            let i = (y * size + x) * 4;
            for k in 0..3 {
                let base = bg[k] * (1.0 - tr * 0.10) + 255.0 * tr * 0.10;
                let col = base * (1.0 - aa / ta) + ac[k] * (aa / ta);
                out[i + k] = col / 255.0 * ta;
            }
            out[i + 3] = ta;
        }
    }
    finish(&out, size)
}

/// Builds a multi-size .ico file (32-bit BMP entries) of the app icon.
pub fn app_ico_bytes() -> Vec<u8> {
    let sizes = [16usize, 20, 24, 32, 40, 48, 64, 128, 256];
    let mut images: Vec<Vec<u8>> = Vec::new();
    for &sz in &sizes {
        let px = app_icon(sz);
        let mut b = Vec::new();
        b.extend_from_slice(&40u32.to_le_bytes());
        b.extend_from_slice(&(sz as i32).to_le_bytes());
        b.extend_from_slice(&((sz * 2) as i32).to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&32u16.to_le_bytes());
        b.extend_from_slice(&[0; 24]);
        for y in (0..sz).rev() {
            for x in 0..sz {
                let i = (y * sz + x) * 4;
                b.extend_from_slice(&[px[i + 2], px[i + 1], px[i], px[i + 3]]);
            }
        }
        let mask_row = sz.div_ceil(32) * 4;
        b.extend(std::iter::repeat_n(0u8, mask_row * sz));
        images.push(b);
    }
    let mut f = Vec::new();
    f.extend_from_slice(&0u16.to_le_bytes());
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len();
    for (k, &sz) in sizes.iter().enumerate() {
        let d = if sz >= 256 { 0u8 } else { sz as u8 };
        f.extend_from_slice(&[d, d, 0, 0]);
        f.extend_from_slice(&1u16.to_le_bytes());
        f.extend_from_slice(&32u16.to_le_bytes());
        f.extend_from_slice(&(images[k].len() as u32).to_le_bytes());
        f.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += images[k].len();
    }
    for img in images {
        f.extend_from_slice(&img);
    }
    f
}
