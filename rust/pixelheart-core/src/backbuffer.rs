use crate::assets::Asset;
use crate::helpers::Rgba;

#[derive(Clone, Copy)]
pub enum BlendMode {
    None,
    Alpha(f32),
    AlphaAdditive(f32),
    MoonPhase {
        blend_op: f32,
        moon_x: f32,
        moon_y: f32,
        r2: f32,
        phase: f32,
    },
}

#[inline]
fn alpha_blend_pixel(src: [u8; 4], dest: &mut [u8], opacity: f32) {
    if src[3] > 0 {
        let src_a = (src[3] as f32 * (1.0 / 255.0)) * opacity;
        let inv_a = 1.0 - src_a;
        dest[0] = (src[0] as f32 * src_a + dest[0] as f32 * inv_a).round() as u8;
        dest[1] = (src[1] as f32 * src_a + dest[1] as f32 * inv_a).round() as u8;
        dest[2] = (src[2] as f32 * src_a + dest[2] as f32 * inv_a).round() as u8;
    }
}

#[inline]
fn alpha_additive_pixel(src: [u8; 4], dest: &mut [u8], opacity: f32) {
    if src[3] > 0 {
        let src_a = (src[3] as f32 * (1.0 / 255.0)) * opacity;
        dest[0] = (src[0] as f32 * src_a + dest[0] as f32).min(255.0).round() as u8;
        dest[1] = (src[1] as f32 * src_a + dest[1] as f32).min(255.0).round() as u8;
        dest[2] = (src[2] as f32 * src_a + dest[2] as f32).min(255.0).round() as u8;
    }
}

pub struct Backbuffer {
    width: usize,
    height: usize,
    buffer: Vec<u8>,
    color: [u8; 4],
    blend: BlendMode,
}

impl Backbuffer {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            buffer: vec![0u8; width * height * 3],
            color: [0; 4],
            blend: BlendMode::None,
        }
    }

    #[inline]
    pub fn width(&self) -> usize {
        self.width
    }

    #[inline]
    pub fn height(&self) -> usize {
        self.height
    }

    /// Raw packed RGB bytes (`width * height * 3`).
    #[inline]
    pub fn rgb_buffer(&self) -> &[u8] {
        &self.buffer
    }

    /// Copies the RGB buffer into an RGBA buffer (`width * height * 4`, alpha=255),
    /// matching HTML Canvas `ImageData`.
    pub fn write_rgba(&self, out: &mut [u8]) {
        debug_assert_eq!(out.len(), self.width * self.height * 4);
        for (src, dst) in self.buffer.chunks_exact(3).zip(out.chunks_exact_mut(4)) {
            dst[0] = src[0];
            dst[1] = src[1];
            dst[2] = src[2];
            dst[3] = 255;
        }
    }

    #[inline]
    pub fn clear(&mut self) -> &mut Self {
        self.buffer.fill(0);
        self.color = [0; 4];
        self.blend = BlendMode::None;
        self
    }

    #[inline]
    pub fn fg_color(&mut self, color: Rgba) -> &mut Self {
        self.color = color.to_u8();
        self
    }

    #[inline]
    pub fn fg_u8(&mut self, r: u8, g: u8, b: u8, a: u8) -> &mut Self {
        self.color = [r, g, b, a];
        self
    }

    #[inline]
    pub fn blend_mode(&mut self, mode: BlendMode) -> &mut Self {
        self.blend = mode;
        self
    }

    #[inline]
    pub fn get_pixel(&self, x: f32, y: f32) -> Rgba {
        if x < 0.0 || x >= self.width as f32 || y < 0.0 || y >= self.height as f32 {
            return Rgba::new(0.0, 0.0, 0.0, 0.0);
        }
        let xi = x.floor() as usize;
        let yi = y.floor() as usize;
        let idx = (yi * self.width + xi) * 3;
        Rgba::new(
            self.buffer[idx] as f32,
            self.buffer[idx + 1] as f32,
            self.buffer[idx + 2] as f32,
            255.0,
        )
    }

    #[inline]
    pub fn set_pixel(&mut self, x: f32, y: f32) -> &mut Self {
        if x < 0.0 || x >= self.width as f32 || y < 0.0 || y >= self.height as f32 {
            return self;
        }
        self.set_pixel_i(x.floor() as usize, y.floor() as usize);
        self
    }

    #[inline]
    pub fn set_pixel_i(&mut self, x: usize, y: usize) {
        let idx = (y * self.width + x) * 3;
        match self.blend {
            BlendMode::None => {
                self.buffer[idx] = self.color[0];
                self.buffer[idx + 1] = self.color[1];
                self.buffer[idx + 2] = self.color[2];
            }
            BlendMode::Alpha(op) => {
                alpha_blend_pixel(self.color, &mut self.buffer[idx..idx + 3], op);
            }
            BlendMode::AlphaAdditive(op) => {
                alpha_additive_pixel(self.color, &mut self.buffer[idx..idx + 3], op);
            }
            BlendMode::MoonPhase { .. } => {}
        }
    }

    pub fn draw_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) -> &mut Self {
        let mut x0i = x0.floor() as i32;
        let mut y0i = y0.floor() as i32;
        let x1i = x1.floor() as i32;
        let y1i = y1.floor() as i32;

        let dx = (x1i - x0i).abs();
        let dy = -(y1i - y0i).abs();
        let sx = if x0i < x1i { 1 } else { -1 };
        let sy = if y0i < y1i { 1 } else { -1 };
        let mut err = dx + dy;

        let w = self.width as i32;
        let h = self.height as i32;

        loop {
            if x0i >= 0 && x0i < w && y0i >= 0 && y0i < h {
                self.set_pixel_i(x0i as usize, y0i as usize);
            }
            if x0i == x1i && y0i == y1i {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                if x0i == x1i {
                    break;
                }
                err += dy;
                x0i += sx;
            }
            if e2 <= dx {
                if y0i == y1i {
                    break;
                }
                err += dx;
                y0i += sy;
            }
        }
        self
    }

    pub fn draw_circle(&mut self, x: f32, y: f32, r: f32) -> &mut Self {
        let xi = x.floor() as i32;
        let yi = y.floor() as i32;
        let ri = r.floor() as i32;

        let mut x_pos = 0i32;
        let mut y_pos = ri;
        let mut decision = 1 - ri;

        let w = self.width as i32;
        let h = self.height as i32;
        let mut plot = |px: i32, py: i32| {
            if px >= 0 && px < w && py >= 0 && py < h {
                self.set_pixel_i(px as usize, py as usize);
            }
        };

        plot(xi + x_pos, yi + y_pos);
        plot(xi - x_pos, yi + y_pos);
        plot(xi + x_pos, yi - y_pos);
        plot(xi - x_pos, yi - y_pos);
        plot(xi + y_pos, yi + x_pos);
        plot(xi - y_pos, yi + x_pos);
        plot(xi + y_pos, yi - x_pos);
        plot(xi - y_pos, yi - x_pos);

        while x_pos < y_pos {
            x_pos += 1;
            if decision <= 0 {
                decision += 2 * x_pos + 1;
            } else {
                y_pos -= 1;
                decision += 2 * (x_pos - y_pos) + 1;
            }
            if x_pos <= y_pos {
                plot(xi + x_pos, yi + y_pos);
                plot(xi - x_pos, yi + y_pos);
                plot(xi + x_pos, yi - y_pos);
                plot(xi - x_pos, yi - y_pos);
                plot(xi + y_pos, yi + x_pos);
                plot(xi - y_pos, yi + x_pos);
                plot(xi + y_pos, yi - x_pos);
                plot(xi - y_pos, yi - x_pos);
            }
        }
        self
    }

    pub fn fill(&mut self, mut x0: f32, mut y0: f32, mut x1: f32, mut y1: f32) -> &mut Self {
        if x0 > x1 {
            std::mem::swap(&mut x0, &mut x1);
        }
        if y0 > y1 {
            std::mem::swap(&mut y0, &mut y1);
        }
        let x0i = (x0.floor() as i32).max(0);
        let x1i = (x1.floor() as i32).min(self.width as i32 - 1);
        let y0i = (y0.floor() as i32).max(0);
        let y1i = (y1.floor() as i32).min(self.height as i32 - 1);

        if x0i > x1i || y0i > y1i {
            return self;
        }
        for y in y0i..=y1i {
            for x in x0i..=x1i {
                self.set_pixel_i(x as usize, y as usize);
            }
        }
        self
    }

    pub fn draw_asset(&mut self, x0: f32, y0: f32, asset: &Asset) -> &mut Self {
        let x0i = x0.floor() as i32;
        let y0i = y0.floor() as i32;
        let min_x = 0.max(-x0i);
        let min_y = 0.max(-y0i);
        let max_x = (asset.width as i32 + x0i).min(self.width as i32) - x0i;
        let max_y = (asset.height as i32 + y0i).min(self.height as i32) - y0i;

        for y in min_y..max_y {
            for x in min_x..max_x {
                let src_idx = (y as usize * asset.width + x as usize) * 4;
                let dx = (x + x0i) as usize;
                let dy = (y + y0i) as usize;
                let dest_idx = (dy * self.width + dx) * 3;
                let src = [
                    asset.data[src_idx],
                    asset.data[src_idx + 1],
                    asset.data[src_idx + 2],
                    asset.data[src_idx + 3],
                ];
                match self.blend {
                    BlendMode::None => {
                        self.buffer[dest_idx] = src[0];
                        self.buffer[dest_idx + 1] = src[1];
                        self.buffer[dest_idx + 2] = src[2];
                    }
                    BlendMode::Alpha(op) => {
                        alpha_blend_pixel(src, &mut self.buffer[dest_idx..dest_idx + 3], op);
                    }
                    BlendMode::AlphaAdditive(op) => {
                        alpha_additive_pixel(src, &mut self.buffer[dest_idx..dest_idx + 3], op);
                    }
                    BlendMode::MoonPhase {
                        blend_op,
                        moon_x,
                        moon_y,
                        r2,
                        phase,
                    } => {
                        let rel_x = dx as f32 - moon_x + 1.0;
                        let rel_y = dy as f32 - moon_y + 1.0;
                        let waxing = phase <= 0.5;
                        let captured_phase =
                            1.0 - (phase - if waxing { 0.0 } else { 0.5 }) * 4.0;
                        let crescent = (r2 - rel_y * rel_y).max(0.0).sqrt();
                        let behind_crescent = rel_x <= crescent * captured_phase;
                        let dist2 = rel_x * rel_x + rel_y * rel_y;
                        let mul = if dist2 > r2 {
                            0.0
                        } else if behind_crescent == waxing {
                            0.1
                        } else if dist2 > r2 - 7.0 {
                            0.4
                        } else {
                            1.0
                        };
                        alpha_blend_pixel(
                            src,
                            &mut self.buffer[dest_idx..dest_idx + 3],
                            blend_op * mul,
                        );
                    }
                }
            }
        }
        self
    }
}
