//! Smooth vector rendering (anti-aliased TrueType) for the launcher.
//!
//! Role: draw the launcher's texts as 8-bit coverage with `fontdue`,
//! blend in linear light (gamma-correct), and trace frames and boxes with rounded
//! corners, anti-aliased by a signed distance function.
//!
//! Inputs: UTF-8 strings, position in real pixels, size in pixels, colour,
//! RGBA8888 buffer of the window.
//! Outputs: pixels of the buffer; advance width of a text.
//!
//! Origin / licence: embedded fonts `fonts/DejaVuSans.ttf` and
//! `fonts/DejaVuSans-Bold.ttf`, DejaVu = Bitstream Vera / Arev (permissive
//! `bitstream-vera` licence, full text in `LICENSE-DejaVu.txt`).
//! Rasterisation: crate `fontdue` 0.9.5 (MIT/Apache), linear coverage 0..255.

use ffx_engine::button_style::{self, Place, Style};
use std::sync::OnceLock;

use fontdue::Font;

/// Regular font, built into the binary (no external file at launch).
const DATA_FONT: &[u8] = include_bytes!("fonts/DejaVuSans.ttf");
/// Bold font for the title and the active labels.
const DATA_FONT_BOLD: &[u8] = include_bytes!("fonts/DejaVuSans-Bold.ttf");

static FONT: OnceLock<Font> = OnceLock::new();
static FONT_BOLD: OnceLock<Font> = OnceLock::new();

/// Font of characters, parsed only once.
fn font_value(bold: bool) -> &'static Font {
    if bold {
        FONT_BOLD.get_or_init(|| {
            Font::from_bytes(DATA_FONT_BOLD, fontdue::FontSettings::default())
                .expect("embedded DejaVu Sans Bold TTF is invalid")
        })
    } else {
        FONT.get_or_init(|| {
            Font::from_bytes(DATA_FONT, fontdue::FontSettings::default())
                .expect("embedded DejaVu Sans TTF is invalid")
        })
    }
}

/// sRGB to linear light table (gamma 2.2), for a correct blend.
fn to_linear() -> &'static [f32; 256] {
    static TABLE: OnceLock<[f32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [0.0f32; 256];
        for (i, v) in t.iter_mut().enumerate() {
            *v = (i as f32 / 255.0).powf(2.2);
        }
        t
    })
}

/// Linear light to sRGB table (inverse of gamma 2.2), over 1025 steps.
fn to_srgb() -> &'static [u8; 1025] {
    static TABLE: OnceLock<[u8; 1025]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [0u8; 1025];
        for (i, v) in t.iter_mut().enumerate() {
            let linear = i as f32 / 1024.0;
            *v = (255.0 * linear.powf(1.0 / 2.2)).round().clamp(0.0, 255.0) as u8;
        }
        t
    })
}

/// Blends a pixel in linear light: the coverage is converted to linear alpha,
/// the old colour too, then back to sRGB. A half grey
/// on a black background thus gives ~186 and not 127 (gamma-correct blend).
fn blend_value(buf: &mut [u8], offset: usize, color_value: [u8; 4], coverage: u8) {
    if coverage == 0 {
        return;
    }
    if coverage == 255 {
        buf[offset..offset + 4].copy_from_slice(&color_value);
        return;
    }
    let linear = to_linear();
    let inverse = to_srgb();
    let alpha = linear[coverage as usize];
    for channel in 0..3 {
        let before_value = linear[buf[offset + channel] as usize];
        let after = linear[color_value[channel] as usize];
        let combine = alpha * after + (1.0 - alpha) * before_value;
        buf[offset + channel] = inverse[(combine * 1024.0).round().clamp(0.0, 1024.0) as usize];
    }
    buf[offset + 3] = 255;
}

/// Advance width of a text, in real pixels (with the right font size).
pub fn text_width(s: &str, pixels: f32, bold: bool) -> f32 {
    s.chars().map(|c| match button(c) { Some(b) => button_width(b, pixels), None => font_value(bold).metrics(c, pixels).advance_width }).sum()
}

/// A controller button, written in a text as one private character (`ui_text::CROSS`...).
#[derive(Clone, Copy)]
pub enum Button { Cross, Circle, Square, Triangle, /** Up and down of the directional pad. */ UpDown, Label(&'static str) }

pub fn button(c: char) -> Option<Button> {
    use Button::*;
    let style = button_style::style();
    let pad = style != Style::PlayStation;
    let [l1, l2, r1, r2] = style.shoulders();
    Some(match c {
        '\u{e001}' => Cross, '\u{e002}' => Circle, '\u{e003}' => Square, '\u{e004}' => Triangle, '\u{e00d}' => UpDown,
        '\u{e005}' => Label(l1), '\u{e006}' => Label(r1), '\u{e007}' => Label(l2), '\u{e008}' => Label(r2),
        '\u{e009}' => Label(if pad { "LS" } else { "L3" }), '\u{e00a}' => Label(if pad { "RS" } else { "R3" }),
        '\u{e00b}' => Label(match style { Style::PlayStation => "START", Style::Xbox => "MENU", _ => "+" }),
        '\u{e00c}' => Label(match style { Style::PlayStation => "SELECT", Style::Xbox => "VIEW", _ => "−" }), '\u{e00e}' => Label("F2"),
        _ => return None,
    })
}

const LABEL: f32 = 0.68;
fn button_width(b: Button, pixels: f32) -> f32 {
    match b { Button::Label(t) => text_width(t, pixels * LABEL, true) + pixels * 0.7, _ => pixels * 1.3 }
}

/// Distance to the segment `a`-`b`.
fn segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1])).clamp(0.0, 1.0);
    (p[0] - a[0] - t * d[0]).hypot(p[1] - a[1] - t * d[1])
}

/// Draws a button in the line of text: a dark disc or plate, and the symbol in the colour everyone knows.
fn draw_button(buf: &mut [u8], w: usize, h: usize, x: f32, base: f32, b: Button, pixels: f32) {
    let style = button_style::style();
    let opaque = |[r, g, b]: [u8; 3]| [r, g, b, 255];
    let (fill, rim) = style.plate();
    let (plate_colour, rim_colour) = (opaque(fill), opaque(rim));
    let width = button_width(b, pixels);
    let (cx, cy) = (x + width / 2.0, base - pixels * 0.36);
    let r = pixels * 0.6;
    let mut paint = |colour: [u8; 4], distance: &dyn Fn(f32, f32) -> f32| {
        for py in (cy - r - 1.0).max(0.0) as usize..((cy + r + 2.0) as usize).min(h) {
            for px in x.max(0.0) as usize..((x + width + 1.0) as usize).min(w) {
                let cover = (0.5 - distance(px as f32 + 0.5 - cx, py as f32 + 0.5 - cy)).clamp(0.0, 1.0);
                if cover > 0.0 { blend_value(buf, (py * w + px) * 4, colour, (cover * 255.0).round() as u8); }
            }
        }
    };
    let line = pixels * 0.06;
    if let Button::Label(t) = b {
        let half = [width / 2.0 - pixels * 0.08, r * 0.82];
        let plate = |u: f32, v: f32| distance_rounded(u, v, 0.0, 0.0, half[0], half[1], pixels * 0.24);
        paint(plate_colour, &plate);
        paint(rim_colour, &|u, v| (plate(u, v) + line * 0.6).abs() - line * 0.6);
        let size = pixels * LABEL;
        trace_text(buf, w, h, cx - text_width(t, size, true) / 2.0, cy + size * 0.36, t, opaque(style.ink(None)), size, true);
        return;
    }
    paint(plate_colour, &|u, v| u.hypot(v) - r);
    paint(rim_colour, &|u, v| (u.hypot(v) - r + line * 0.6).abs() - line * 0.6);
    let s = r * 0.5;
    let place = match b { Button::Cross => Some(Place::Bottom), Button::Circle => Some(Place::Right), Button::Square => Some(Place::Left), Button::Triangle => Some(Place::Top), _ => None };
    if let (Some(place), true) = (place, style != Style::PlayStation) {
        let (letter, size) = (style.letter(place), pixels * 0.78);
        trace_text(buf, w, h, cx - text_width(letter, size, true) / 2.0, cy + size * 0.36, letter, opaque(style.ink(Some(place))), size, true);
        return;
    }
    let closed = |p: [f32; 2], q: &[[f32; 2]]| (0..q.len()).map(|i| segment(p, q[i], q[(i + 1) % q.len()])).fold(f32::MAX, f32::min);
    match b {
        Button::Cross => paint([134, 172, 255, 255], &|u, v| segment([u, v], [-s, -s], [s, s]).min(segment([u, v], [s, -s], [-s, s])) - line),
        Button::Circle => paint([255, 112, 112, 255], &|u, v| (u.hypot(v) - s * 1.12).abs() - line),
        Button::Square => paint([245, 150, 222, 255], &|u, v| closed([u, v], &[[-s, -s], [s, -s], [s, s], [-s, s]]) - line),
        Button::Triangle => paint([88, 224, 176, 255], &|u, v| closed([u, v], &[[0.0, -s * 1.25], [s * 1.15, s * 0.75], [-s * 1.15, s * 0.75]]) - line),
        _ => for d in [-1.0f32, 1.0] {
            // Two filled arrow heads.
            paint(opaque(style.ink(None)), &|u, v| { let v = v * d; (s * 0.25 - v).max((v - s * 1.15) * 0.75 + u.abs() * 0.75) });
        },
    }
}

/// Recommended height of a line for a given size (line spacing included).
pub fn line_height(pixels: f32) -> f32 {
    pixels * 1.45
}

/// Draws an anti-aliased text. `x` is the origin of the first letter, `base_line`
/// the baseline (the descenders go below it). Returns the total advance.
pub fn trace_text(buf: &mut [u8], w: usize, h: usize, x: f32, base_line: f32,
                   s: &str, color_value: [u8; 4], pixels: f32, bold: bool) -> f32 {
    let mut cursor = 0.0f32;
    let font = font_value(bold);
    for ch in s.chars() {
        if let Some(b) = button(ch) {
            draw_button(buf, w, h, x + cursor, base_line, b, pixels);
            cursor += button_width(b, pixels);
            continue;
        }
        let (metrics_value, coverage) = font.rasterize(ch, pixels);
        let start_x = (x + cursor + metrics_value.xmin as f32).floor() as i64;
        // `ymin` is the BOTTOM edge of the bitmap relative to the baseline (measured:
        // 'A' ymin=0 h=15, 'g' ymin=-5 h=17). The top edge is therefore baseline - ymin - h.
        let start_y = (base_line - metrics_value.ymin as f32 - metrics_value.height as f32).floor() as i64;
        for row in 0..metrics_value.height {
            let py = start_y + row as i64;
            if py < 0 || py >= h as i64 { continue; }
            for column in 0..metrics_value.width {
                let px = start_x + column as i64;
                if px < 0 || px >= w as i64 { continue; }
                let couv = coverage[row * metrics_value.width + column];
                if couv == 0 { continue; }
                blend_value(buf, (py as usize * w + px as usize) * 4, color_value, couv);
            }
        }
        cursor += metrics_value.advance_width;
    }
    cursor
}

/// Fills a rectangle with sharp edges (panel background, bars).
pub fn fill_rect(buf: &mut [u8], w: usize, h: usize, x: usize, y: usize,
                    width_value: usize, height_value: usize, color_value: [u8; 4]) {
    for py in y..(y + height_value).min(h) {
        for px in x..(x + width_value).min(w) {
            let o = (py * w + px) * 4;
            buf[o..o + 4].copy_from_slice(&color_value);
        }
    }
}

/// Signed distance to a rounded rectangle (negative inside).
fn distance_rounded(px: f32, py: f32, cx: f32, cy: f32, half_l: f32, half_h: f32, radius_value: f32) -> f32 {
    let qx = (px - cx).abs() - (half_l - radius_value);
    let qy = (py - cy).abs() - (half_h - radius_value);
    let outside = (qx.max(0.0) * qx.max(0.0) + qy.max(0.0) * qy.max(0.0)).sqrt();
    outside + qx.max(qy).min(0.0) - radius_value
}

/// Anti-aliased frame with rounded corners. The thickness is in real pixels.
pub fn rounded_frame(buf: &mut [u8], w: usize, h: usize, x: usize, y: usize,
                     width_value: usize, height_value: usize, radius_value: f32, thickness: f32, color_value: [u8; 4]) {
    let (cx, cy) = (x as f32 + width_value as f32 / 2.0, y as f32 + height_value as f32 / 2.0);
    let (dl, dh) = (width_value as f32 / 2.0, height_value as f32 / 2.0);
    let half_value = thickness / 2.0;
    for py in y..(y + height_value).min(h) {
        for px in x..(x + width_value).min(w) {
            let d = distance_rounded(px as f32 + 0.5, py as f32 + 0.5, cx, cy, dl, dh, radius_value);
            let coverage = ((half_value + 0.5 - d.abs()) / 1.0).clamp(0.0, 1.0);
            if coverage > 0.0 {
                blend_value(buf, (py * w + px) * 4, color_value, (coverage * 255.0).round() as u8);
            }
        }
    }
}

/// Anti-aliased fill of a rounded rectangle (help bubbles).
pub fn fill_rounded(buf: &mut [u8], w: usize, h: usize, x: usize, y: usize,
                       width_value: usize, height_value: usize, radius_value: f32, color_value: [u8; 4]) {
    let (cx, cy) = (x as f32 + width_value as f32 / 2.0, y as f32 + height_value as f32 / 2.0);
    let (dl, dh) = (width_value as f32 / 2.0, height_value as f32 / 2.0);
    for py in y..(y + height_value).min(h) {
        for px in x..(x + width_value).min(w) {
            let d = distance_rounded(px as f32 + 0.5, py as f32 + 0.5, cx, cy, dl, dh, radius_value);
            let coverage = (0.5 - d).clamp(0.0, 1.0);
            if coverage > 0.0 {
                blend_value(buf, (py * w + px) * 4, color_value, (coverage * 255.0).round() as u8);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_with_accents_and_dashes_measurements() {
        for size_value in [17.0, 20.0, 40.0] {
            assert!(text_width("é è à ç ô É « » —", size_value, false) > 0.0);
            assert!(text_width("Final Fantasy X", size_value, true) > 0.0);
        }
        assert!(text_width("mmmmm", 20.0, false) > text_width("iiiii", 20.0, false));
    }

    #[test]
    fn coverage_antialiased_present() {
        let (m, bitmap) = font_value(false).rasterize('A', 20.0);
        assert!(m.width > 4 && m.height > 4);
        assert!(bitmap.iter().any(|v| *v > 0 && *v < 255), "no partial pixels: text not smoothed");
    }

    #[test]
    fn blend_gamma_correct() {
        let l = to_linear();
        let inv = to_srgb();
        let combine = 0.5 * l[255] + 0.5 * l[0];
        assert!(inv[(combine * 1024.0).round() as usize] > 150, "non-gamma-correct blend");
    }

    #[test]
    fn text_and_frame_draw_without_overflow() {
        let (w, h) = (200, 60);
        let mut buf = vec![0u8; w * h * 4];
        let advance_value = trace_text(&mut buf, w, h, 2.0, 30.0, "Options é —", [255, 255, 255, 255], 20.0, false);
        assert!(advance_value > 0.0);
        rounded_frame(&mut buf, w, h, 1, 1, 40, 20, 6.0, 2.0, [200, 220, 255, 255]);
        fill_rounded(&mut buf, w, h, 60, 1, 40, 20, 6.0, [20, 30, 60, 255]);
        assert!(buf.iter().any(|v| *v != 0));
    }
}
