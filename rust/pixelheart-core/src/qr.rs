use crate::backbuffer::Backbuffer;
use qrcode::{Color, EcLevel, QrCode};

/// Dimmed white for LED matrix QR quiet zone / light modules so LED light bloom
/// doesn't wash out adjacent dark modules on phone cameras.
const QR_LIGHT: (u8, u8, u8) = (145, 145, 145);
const QR_DARK: (u8, u8, u8) = (0, 0, 0);

/// Fallback URL used if a custom URL is too long to encode inside a 32px-tall QR code.
const FALLBACK_CONNECT_URL: &str = "http://pixelheart.local";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QrBadge {
    SetupWifi,
    ConnectedHeart,
}

/// Renders a scannable QR code on the left half of a 64x32 backbuffer plus
/// a status icon badge and crisp 5px pixel label ("SETUP" or "CONNECT") on the right half.
pub fn render_qr_screen(
    bb: &mut Backbuffer,
    payload: &str,
    badge: QrBadge,
    tick: u64,
) -> Result<(), String> {
    let code = QrCode::with_error_correction_level(payload.as_bytes(), EcLevel::L)
        .map_err(|e| format!("QR encode failed for '{}': {}", payload, e))?;

    let qr_size = code.width();
    let h = bb.height();
    let w = bb.width();

    if qr_size > h {
        return Err(format!(
            "QR code ({}x{}) exceeds matrix height ({}) for '{}'",
            qr_size, qr_size, h, payload
        ));
    }

    bb.clear();

    let quiet = ((h - qr_size) / 2).min(4);
    let box_size = qr_size + quiet * 2;
    let origin_x = if w >= box_size + 24 {
        1
    } else {
        (w.saturating_sub(box_size)) / 2
    };
    let origin_y = (h - box_size) / 2;

    bb.fg_u8(QR_LIGHT.0, QR_LIGHT.1, QR_LIGHT.2, 255).fill(
        origin_x as f32,
        origin_y as f32,
        (origin_x + box_size - 1) as f32,
        (origin_y + box_size - 1) as f32,
    );

    bb.fg_u8(QR_DARK.0, QR_DARK.1, QR_DARK.2, 255);
    for y in 0..qr_size {
        for x in 0..qr_size {
            if code[(x, y)] == Color::Dark {
                bb.set_pixel_i(origin_x + quiet + x, origin_y + quiet + y);
            }
        }
    }

    let right_start = origin_x + box_size;
    let icon_cx = right_start + (w.saturating_sub(right_start)) / 2;
    match badge {
        QrBadge::SetupWifi => {
            draw_wifi_icon(bb, icon_cx as i32, 11, tick);
            draw_pixel_text_centered(bb, "SETUP", right_start, w, 20, (110, 205, 255));
        }
        QrBadge::ConnectedHeart => {
            draw_heart_icon(bb, icon_cx as i32, 11, tick);
            draw_pixel_text_centered(bb, "CONNECT", right_start, w, 20, (210, 210, 210));
        }
    }

    Ok(())
}

/// Builds a standard ZXing Wi-Fi join QR payload for an open (passwordless) setup AP,
/// supported natively by iOS Camera (11+) and Android Camera (10+).
pub fn wifi_join_qr_payload(ssid: &str) -> String {
    let mut escaped = String::with_capacity(ssid.len());
    for ch in ssid.chars() {
        if matches!(ch, '\\' | ';' | ',' | ':' | '"') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    format!("WIFI:T:nopass;S:{};;", escaped)
}

/// Renders the first-run Setup AP Wi-Fi join QR code + Wi-Fi arcs + "SETUP" label.
pub fn render_setup_wifi_qr_screen(bb: &mut Backbuffer, ap_ssid: &str, tick: u64) -> Result<(), String> {
    let payload = wifi_join_qr_payload(ap_ssid);
    render_qr_screen(bb, &payload, QrBadge::SetupWifi, tick)
}

/// Renders the "Connect" visualization QR screen for `url`, falling back to
/// `http://pixelheart.local` if `url` is empty or too long to fit on the 32px display.
pub fn render_connect_screen(bb: &mut Backbuffer, url: &str, tick: u64) {
    let trimmed = url.trim();
    if trimmed.is_empty() || render_qr_screen(bb, trimmed, QrBadge::ConnectedHeart, tick).is_err() {
        let _ = render_qr_screen(bb, FALLBACK_CONNECT_URL, QrBadge::ConnectedHeart, tick);
    }
}

/// Renders an animated "STARTING" screen while booting, reconnecting, or joining Wi-Fi.
pub fn render_connecting_screen(bb: &mut Backbuffer, tick: u64) {
    bb.clear();
    let w = bb.width();
    let cx = (w / 2) as i32;
    draw_heart_icon(bb, cx, 9, tick);
    draw_pixel_text_centered(bb, "STARTING", 0, w, 17, (215, 215, 215));

    let active = ((tick / 10) % 3) as i32;
    for i in 0..3 {
        let brightness = if i == active { 220 } else { 55 };
        let dx = cx + (i - 1) * 5;
        let dy = 25;
        bb.fg_u8(brightness, brightness, brightness, 255)
            .fill((dx - 1) as f32, dy as f32, dx as f32, (dy + 1) as f32);
    }
}

/// Proportional 5px-tall bitmap glyph lookup for crisp 64x32 LED matrix labels.
fn glyph_rows(ch: char) -> Option<&'static [&'static str; 5]> {
    match ch.to_ascii_uppercase() {
        'A' => Some(&[".#.", "#.#", "###", "#.#", "#.#"]),
        'C' => Some(&[".##", "#..", "#..", "#..", ".##"]),
        'D' => Some(&["##.", "#.#", "#.#", "#.#", "##."]),
        'E' => Some(&["###", "#..", "##.", "#..", "###"]),
        'G' => Some(&[".##", "#..", "#.#", "#.#", ".##"]),
        'I' => Some(&["#", "#", "#", "#", "#"]),
        'N' => Some(&["#..#", "##.#", "#.##", "#..#", "#..#"]),
        'O' => Some(&[".#.", "#.#", "#.#", "#.#", ".#."]),
        'P' => Some(&["###", "#.#", "###", "#..", "#.."]),
        'R' => Some(&["##.", "#.#", "##.", "#.#", "#.#"]),
        'S' => Some(&[".##", "#..", ".#.", "..#", "##."]),
        'T' => Some(&["###", ".#.", ".#.", ".#.", ".#."]),
        'U' => Some(&["#.#", "#.#", "#.#", "#.#", "###"]),
        _ => None,
    }
}

pub fn measure_pixel_text(text: &str) -> usize {
    let mut width = 0usize;
    let mut first = true;
    for ch in text.chars() {
        if let Some(rows) = glyph_rows(ch) {
            if !first {
                width += 1;
            }
            width += rows[0].len();
            first = false;
        }
    }
    width
}

fn draw_pixel_text_centered(
    bb: &mut Backbuffer,
    text: &str,
    x_min: usize,
    x_max: usize,
    y_top: usize,
    color: (u8, u8, u8),
) {
    let text_w = measure_pixel_text(text);
    let avail = x_max.saturating_sub(x_min);
    let mut x = x_min + avail.saturating_sub(text_w) / 2;

    bb.fg_u8(color.0, color.1, color.2, 255);
    for ch in text.chars() {
        let Some(rows) = glyph_rows(ch) else {
            continue;
        };
        for (row_i, row) in rows.iter().enumerate() {
            for (col_i, byte) in row.bytes().enumerate() {
                if byte == b'#' {
                    bb.set_pixel_i(x + col_i, y_top + row_i);
                }
            }
        }
        x += rows[0].len() + 1;
    }
}

fn draw_wifi_icon(bb: &mut Backbuffer, cx: i32, cy: i32, tick: u64) {
    let phase = (tick / 12) % 4;
    let c_on = (70u8, 190u8, 255u8);
    let c_dim = (22u8, 55u8, 80u8);

    bb.fg_u8(c_on.0, c_on.1, c_on.2, 255)
        .fill((cx - 1) as f32, (cy + 3) as f32, cx as f32, (cy + 4) as f32);

    let radii = [(3.8_f32, 1u64), (6.8_f32, 2u64), (9.8_f32, 3u64)];
    for (r, min_phase) in radii {
        let col = if phase >= min_phase { c_on } else { c_dim };
        bb.fg_u8(col.0, col.1, col.2, 255);
        for deg in -45i32..=45i32 {
            let rad = (deg as f32).to_radians();
            let px = (cx as f32 + rad.sin() * r).round();
            let py = ((cy + 3) as f32 - rad.cos() * r).round();
            bb.set_pixel(px, py);
        }
    }
}

fn draw_heart_icon(bb: &mut Backbuffer, cx: i32, cy: i32, tick: u64) {
    const HEART: [&str; 8] = [
        ".##...##.",
        "####.####",
        "#########",
        "#########",
        ".#######.",
        "..#####..",
        "...###...",
        "....#....",
    ];
    let pulse = (((tick as f32) * 0.12).sin() * 0.25 + 0.75).clamp(0.4, 1.0);
    let r = (240.0 * pulse) as u8;
    let g = (40.0 * pulse) as u8;
    let b = (90.0 * pulse) as u8;

    bb.fg_u8(r, g, b, 255);
    let ox = cx - 4;
    let oy = cy - 4;
    for (row_i, row) in HEART.iter().enumerate() {
        for (col_i, ch) in row.bytes().enumerate() {
            if ch == b'#' {
                bb.set_pixel((ox + col_i as i32) as f32, (oy + row_i as i32) as f32);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MATRIX_HEIGHT, MATRIX_WIDTH};

    #[test]
    fn pixel_labels_fit_in_right_panel_width() {
        assert_eq!(measure_pixel_text("CONNECT"), 29);
        assert_eq!(measure_pixel_text("STARTING"), 30);
        assert_eq!(measure_pixel_text("SETUP"), 19);
        // Right half beside a 31px QR box is 32px wide (x=32..64).
        assert!(measure_pixel_text("CONNECT") <= 32);
        assert!(measure_pixel_text("STARTING") <= 32);
        assert!(measure_pixel_text("SETUP") <= 32);
    }

    #[test]
    fn renders_setup_connect_and_starting_screens_on_64x32() {
        let mut bb = Backbuffer::new(MATRIX_WIDTH, MATRIX_HEIGHT);
        render_qr_screen(&mut bb, "http://10.42.0.1", QrBadge::SetupWifi, 0).unwrap();
        assert!(bb.rgb_buffer().iter().any(|&b| b > 0));

        render_qr_screen(
            &mut bb,
            "http://192.168.100.200",
            QrBadge::ConnectedHeart,
            15,
        )
        .unwrap();
        assert!(bb.rgb_buffer().iter().any(|&b| b > 0));

        render_connecting_screen(&mut bb, 5);
        assert!(bb.rgb_buffer().iter().any(|&b| b > 0));
    }

    #[test]
    fn connect_screen_falls_back_cleanly_for_empty_or_oversized_url() {
        let mut bb = Backbuffer::new(MATRIX_WIDTH, MATRIX_HEIGHT);
        render_connect_screen(&mut bb, "", 0);
        assert!(bb.rgb_buffer().iter().any(|&b| b > 0));

        let long_url = format!("http://{}.example.com", "a".repeat(120));
        render_connect_screen(&mut bb, &long_url, 10);
        assert!(bb.rgb_buffer().iter().any(|&b| b > 0));
    }

    #[test]
    fn setup_wifi_join_qr_formats_and_fits_on_64x32() {
        assert_eq!(
            wifi_join_qr_payload("pixelheart_a1b2"),
            "WIFI:T:nopass;S:pixelheart_a1b2;;"
        );
        assert_eq!(
            wifi_join_qr_payload("my;net:1"),
            "WIFI:T:nopass;S:my\\;net\\:1;;"
        );

        let mut bb = Backbuffer::new(MATRIX_WIDTH, MATRIX_HEIGHT);
        render_setup_wifi_qr_screen(&mut bb, "pixelheart_a1b2", 0).unwrap();
        assert!(bb.rgb_buffer().iter().any(|&b| b > 0));
    }
}
