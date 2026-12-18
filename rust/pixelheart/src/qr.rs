use pixelheart_core::backbuffer::Backbuffer;
use qrcode::{Color, EcLevel, QrCode};

/// Dimmed white for LED matrix QR quiet zone / light modules so LED light bloom
/// doesn't wash out adjacent dark modules on phone cameras.
const QR_LIGHT: (u8, u8, u8) = (145, 145, 145);
const QR_DARK: (u8, u8, u8) = (0, 0, 0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QrBadge {
    SetupWifi,
    ConnectedHeart,
}

/// Renders a scannable QR code on the left half of a 64x32 backbuffer plus
/// a status icon badge on the right half.
pub fn render_qr_screen(bb: &mut Backbuffer, payload: &str, badge: QrBadge, tick: u64) -> Result<(), String> {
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

    // Place QR with equal quiet zone vertically (at least 1px, ideally 3-5px for V1/V2).
    let quiet = ((h - qr_size) / 2).min(4);
    let box_size = qr_size + quiet * 2;
    let origin_x = if w >= box_size + 24 {
        // Leave room on the right half for status icon.
        1
    } else {
        (w.saturating_sub(box_size)) / 2
    };
    let origin_y = (h - box_size) / 2;

    // Light quiet-zone background rectangle
    bb.fg_u8(QR_LIGHT.0, QR_LIGHT.1, QR_LIGHT.2, 255).fill(
        origin_x as f64,
        origin_y as f64,
        (origin_x + box_size - 1) as f64,
        (origin_y + box_size - 1) as f64,
    );

    // Draw dark QR modules
    bb.fg_u8(QR_DARK.0, QR_DARK.1, QR_DARK.2, 255);
    for y in 0..qr_size {
        for x in 0..qr_size {
            if code[(x, y)] == Color::Dark {
                bb.set_pixel_i(origin_x + quiet + x, origin_y + quiet + y);
            }
        }
    }

    // Draw status icon in remaining right space
    let icon_cx = origin_x + box_size + (w.saturating_sub(origin_x + box_size)) / 2;
    let icon_cy = h / 2;
    match badge {
        QrBadge::SetupWifi => draw_wifi_icon(bb, icon_cx as i32, icon_cy as i32, tick),
        QrBadge::ConnectedHeart => draw_heart_icon(bb, icon_cx as i32, icon_cy as i32, tick),
    }

    Ok(())
}

/// Renders an animated connecting screen while joining the user's Wi-Fi network.
pub fn render_connecting_screen(bb: &mut Backbuffer, tick: u64) {
    bb.clear();
    let cx = (bb.width() / 2) as i32;
    let cy = (bb.height() / 2) as i32;
    draw_heart_icon(bb, cx, cy - 4, tick);

    // Three pulsing progress dots underneath
    let active = ((tick / 10) % 3) as i32;
    for i in 0..3 {
        let brightness = if i == active { 220 } else { 55 };
        let dx = cx + (i - 1) * 5;
        let dy = cy + 8;
        bb.fg_u8(brightness, brightness, brightness, 255)
            .fill((dx - 1) as f64, dy as f64, dx as f64, (dy + 1) as f64);
    }
}

fn draw_wifi_icon(bb: &mut Backbuffer, cx: i32, cy: i32, tick: u64) {
    let phase = (tick / 12) % 4;
    let c_on = (70u8, 190u8, 255u8);
    let c_dim = (22u8, 55u8, 80u8);

    // Bottom dot
    bb.fg_u8(c_on.0, c_on.1, c_on.2, 255)
        .fill((cx - 1) as f64, (cy + 5) as f64, cx as f64, (cy + 6) as f64);

    // Three concentric top arcs
    let radii = [(4.0, 1u64), (7.5, 2u64), (11.0, 3u64)];
    for (r, min_phase) in radii {
        let col = if phase >= min_phase { c_on } else { c_dim };
        bb.fg_u8(col.0, col.1, col.2, 255);
        for deg in -45i32..=45i32 {
            let rad = (deg as f64).to_radians();
            let px = (cx as f64 + rad.sin() * r).round();
            let py = ((cy + 5) as f64 - rad.cos() * r).round();
            bb.set_pixel(px, py);
        }
    }
}

fn draw_heart_icon(bb: &mut Backbuffer, cx: i32, cy: i32, tick: u64) {
    // 9x8 pixel-art heart with gentle pulse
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
    let pulse = (((tick as f64) * 0.12).sin() * 0.25 + 0.75).clamp(0.4, 1.0);
    let r = (240.0 * pulse) as u8;
    let g = (40.0 * pulse) as u8;
    let b = (90.0 * pulse) as u8;

    bb.fg_u8(r, g, b, 255);
    let ox = cx - 4;
    let oy = cy - 4;
    for (row_i, row) in HEART.iter().enumerate() {
        for (col_i, ch) in row.bytes().enumerate() {
            if ch == b'#' {
                bb.set_pixel((ox + col_i as i32) as f64, (oy + row_i as i32) as f64);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelheart_core::{MATRIX_HEIGHT, MATRIX_WIDTH};

    #[test]
    fn renders_setup_and_lan_ip_qr_codes_on_64x32() {
        let mut bb = Backbuffer::new(MATRIX_WIDTH, MATRIX_HEIGHT);
        render_qr_screen(&mut bb, "http://10.42.0.1", QrBadge::SetupWifi, 0).unwrap();
        assert!(bb.rgb_buffer().iter().any(|&b| b > 0));

        render_qr_screen(&mut bb, "http://192.168.100.200", QrBadge::ConnectedHeart, 15).unwrap();
        assert!(bb.rgb_buffer().iter().any(|&b| b > 0));

        render_connecting_screen(&mut bb, 5);
        assert!(bb.rgb_buffer().iter().any(|&b| b > 0));
    }
}
