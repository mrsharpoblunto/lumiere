use crate::assets::*;
use crate::backbuffer::{Backbuffer, BlendMode};
use crate::flow_grid::FlowGrid;
use crate::helpers::{Rgba, Rng, Vec2};
use crate::suncalc::{
    get_day_period, get_moon_phase, get_times, local_day_and_midnight, DayPeriod, SunInfo,
};
use crate::viz::{DebugParamInfo, DebugParamKind, FrameContext, Visualization};

const MAX_STARS: usize = 96;
const MAX_CLOUDS: usize = 4;
const MIN_CLOUD_SPEED: f32 = 0.005;
const MAX_CLOUD_SPEED: f32 = 0.01;
const MIN_FOLIAGE_TTL: f32 = 128.0;
const MAX_FOLIAGE_TTL: f32 = 256.0;
const FOLIAGE_ADJUSTMENTS: usize = 16;

const MAX_PARTICLES: usize = 8;
const PARTICLE_FALL_SPEED: f32 = 0.05;
const PARTICLE_MIN_X: f32 = 0.3;

const FLOW_GRID_RESOLUTION: usize = 8;
const MAX_ATTRACTOR_DISTANCE: f32 = 8.0;
const ATTRACTOR_STRENGTH: f32 = 1.0;
const ATTRACTOR_MIN_VELOCITY: f32 = 0.02;
const ATTRACTOR_MAX_VELOCITY: f32 = 0.04;
const BASE_FRAME_TIME: f32 = 16.0;

#[derive(Clone, Copy)]
struct Palette {
    id: u8,
    sky_bottom: Rgba,
    sky_top: Rgba,
    foliage_dark: Rgba,
    foliage_mid: Rgba,
    foliage_light: Rgba,
    background: &'static Asset,
    foliage: &'static Asset,
    clouds: [&'static Asset; 5],
    is_night: bool,
}

const DAY_PALETTE: Palette = Palette {
    id: 0,
    sky_bottom: Rgba::new(179.0, 206.0, 191.0, 255.0),
    sky_top: Rgba::new(98.0, 175.0, 203.0, 255.0),
    foliage_dark: Rgba::new(132.0, 96.0, 99.0, 255.0),
    foliage_mid: Rgba::new(202.0, 104.0, 107.0, 255.0),
    foliage_light: Rgba::new(227.0, 171.0, 173.0, 255.0),
    background: &CHERRY_BLOSSOM_BACKGROUND,
    foliage: &CHERRY_BLOSSOM_FOLIAGE,
    clouds: [
        &CHERRY_BLOSSOM_CLOUD_1,
        &CHERRY_BLOSSOM_CLOUD_2,
        &CHERRY_BLOSSOM_CLOUD_3,
        &CHERRY_BLOSSOM_CLOUD_4,
        &CHERRY_BLOSSOM_CLOUD_5,
    ],
    is_night: false,
};

const SUNX_PALETTE: Palette = Palette {
    id: 1,
    sky_bottom: Rgba::new(251.0, 66.0, 1.0, 255.0),
    sky_top: Rgba::new(30.0, 51.0, 100.0, 255.0),
    foliage_dark: Rgba::new(134.0, 60.0, 83.0, 255.0),
    foliage_mid: Rgba::new(233.0, 28.0, 84.0, 255.0),
    foliage_light: Rgba::new(227.0, 111.0, 142.0, 255.0),
    background: &CHERRY_BLOSSOM_BACKGROUND_SUNSET,
    foliage: &CHERRY_BLOSSOM_FOLIAGE_SUNSET,
    clouds: [
        &CHERRY_BLOSSOM_CLOUD_1_SUNSET,
        &CHERRY_BLOSSOM_CLOUD_2_SUNSET,
        &CHERRY_BLOSSOM_CLOUD_3_SUNSET,
        &CHERRY_BLOSSOM_CLOUD_4_SUNSET,
        &CHERRY_BLOSSOM_CLOUD_5_SUNSET,
    ],
    is_night: false,
};

const NIGHT_PALETTE: Palette = Palette {
    id: 2,
    sky_bottom: Rgba::new(17.0, 45.0, 77.0, 255.0),
    sky_top: Rgba::new(11.0, 31.0, 36.0, 255.0),
    foliage_dark: Rgba::new(28.0, 37.0, 63.0, 255.0),
    foliage_mid: Rgba::new(27.0, 51.0, 178.0, 255.0),
    foliage_light: Rgba::new(116.0, 140.0, 228.0, 255.0),
    background: &CHERRY_BLOSSOM_BACKGROUND_NIGHT,
    foliage: &CHERRY_BLOSSOM_FOLIAGE_NIGHT,
    clouds: [
        &CHERRY_BLOSSOM_CLOUD_1_NIGHT,
        &CHERRY_BLOSSOM_CLOUD_2_NIGHT,
        &CHERRY_BLOSSOM_CLOUD_3_NIGHT,
        &CHERRY_BLOSSOM_CLOUD_4_NIGHT,
        &CHERRY_BLOSSOM_CLOUD_5_NIGHT,
    ],
    is_night: true,
};

struct Attractor {
    x: f32,
    y: f32,
    dx: f32,
    strength: f32,
    max_distance: f32,
}

struct Cloud {
    idx: usize,
    x: f32,
    y: f32,
    vx: f32,
}

struct Flicker {
    x: f32,
    y: f32,
    ttl: f32,
    color: Rgba,
}

struct Particle {
    x: f32,
    y: f32,
    color: Rgba,
}

struct Star {
    x: f32,
    y: f32,
    color: Rgba,
}

pub struct Bonsai {
    width: usize,
    height: usize,
    cx: f32,
    grid: FlowGrid,
    attractors: [Attractor; 2],
    clouds: Vec<Cloud>,
    foliage_flicker: Vec<Flicker>,
    particles: Vec<Particle>,
    stars: Vec<Star>,
    prev_local_day: Option<i64>,
    prev_lat: f64,
    prev_lon: f64,
    phase: f32,
    day: Option<SunInfo>,
    debug_time_of_day: f64,
    debug_moon_phase: f64,
    rng: Rng,
}

impl Bonsai {
    pub fn new(width: usize, height: usize, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let mk_att = |rng: &mut Rng| Attractor {
            x: rng.next_f32() * FLOW_GRID_RESOLUTION as f32,
            y: rng.next_f32() * FLOW_GRID_RESOLUTION as f32,
            dx: rng.next_f32() * (ATTRACTOR_MAX_VELOCITY - ATTRACTOR_MIN_VELOCITY)
                + ATTRACTOR_MIN_VELOCITY,
            strength: ATTRACTOR_STRENGTH,
            max_distance: MAX_ATTRACTOR_DISTANCE,
        };
        let a0 = mk_att(&mut rng);
        let a1 = mk_att(&mut rng);
        Self {
            width,
            height,
            cx: (width / 2) as f32,
            grid: FlowGrid::new(width, height, FLOW_GRID_RESOLUTION, FLOW_GRID_RESOLUTION),
            attractors: [a0, a1],
            clouds: Vec::with_capacity(MAX_CLOUDS),
            foliage_flicker: Vec::with_capacity(FOLIAGE_ADJUSTMENTS),
            particles: Vec::with_capacity(MAX_PARTICLES),
            stars: Vec::with_capacity(MAX_STARS),
            prev_local_day: None,
            prev_lat: f64::NAN,
            prev_lon: f64::NAN,
            phase: 0.0,
            day: None,
            debug_time_of_day: -1.0,
            debug_moon_phase: -1.0,
            rng,
        }
    }
}

impl Visualization for Bonsai {
    fn name(&self) -> &'static str {
        "Bonsai"
    }

    fn audio(&self) -> Option<&'static str> {
        None
    }

    fn volume(&self) -> u8 {
        12
    }

    fn debug_params(&self) -> Vec<DebugParamInfo> {
        vec![
            DebugParamInfo {
                name: "timeOfDay",
                kind: DebugParamKind::Time,
                value: self.debug_time_of_day,
            },
            DebugParamInfo {
                name: "moonPhase",
                kind: DebugParamKind::Number {
                    min: 0.0,
                    max: 1.0,
                    increment: 0.01,
                },
                value: self.debug_moon_phase,
            },
        ]
    }

    fn set_debug_param(&mut self, name: &str, value: f64) {
        match name {
            "timeOfDay" => self.debug_time_of_day = value,
            "moonPhase" => self.debug_moon_phase = value,
            _ => {}
        }
    }

    fn run(&mut self, bb: &mut Backbuffer, ctx: &FrameContext) -> Option<&'static str> {
        let speed = ctx.dt_ms as f32 / BASE_FRAME_TIME;
        let w = self.width as f32;
        let h = self.height as f32;

        let mut t = ctx.unix_ms;
        if self.debug_time_of_day >= 0.0 {
            let (_, midnight_utc_ms) = local_day_and_midnight(t, ctx.tz_offset_secs);
            t = midnight_utc_ms + self.debug_time_of_day * 1000.0;
        }

        let (local_day, midnight_utc_ms) = local_day_and_midnight(t, ctx.tz_offset_secs);
        if self.prev_local_day != Some(local_day)
            || self.prev_lat != ctx.latitude
            || self.prev_lon != ctx.longitude
        {
            self.prev_lat = ctx.latitude;
            self.prev_lon = ctx.longitude;
            let midday = midnight_utc_ms + 12.0 * 3_600_000.0;
            let times = get_times(midday, ctx.latitude, ctx.longitude);
            self.phase = get_moon_phase(midday) as f32;
            let (sunrise_day, _) = local_day_and_midnight(times.sunrise, ctx.tz_offset_secs);
            if times.sunrise.is_finite()
                && times.sunset.is_finite()
                && sunrise_day == local_day
            {
                let sun_rise_start = times.sunrise;
                let sun_rise_end = times.golden_hour_end;
                let sun_set_start = times.golden_hour;
                let sun_set_end = times.sunset;
                self.day = Some(SunInfo {
                    sun_rise_start,
                    sun_rise_end,
                    sun_set_start,
                    sun_set_end,
                    sun_rise_peak: sun_rise_start + (sun_rise_end - sun_rise_start) / 2.0,
                    sun_set_peak: sun_set_start + (sun_set_end - sun_set_start) / 2.0,
                });
                self.prev_local_day = Some(local_day);
            }
        }

        let phase = if self.debug_moon_phase >= 0.0 {
            self.debug_moon_phase as f32
        } else {
            self.phase
        };

        let Some(day) = self.day else {
            return None;
        };

        let day_period = get_day_period(t, &day);
        let (palette1, palette2, palette_lerp_f64) = match day_period {
            DayPeriod::SunriseStart => (
                &NIGHT_PALETTE,
                &SUNX_PALETTE,
                (t - day.sun_rise_start) / (day.sun_rise_peak - day.sun_rise_start),
            ),
            DayPeriod::SunriseEnd => (
                &SUNX_PALETTE,
                &DAY_PALETTE,
                (t - day.sun_rise_peak) / (day.sun_rise_end - day.sun_rise_peak),
            ),
            DayPeriod::Day => (&DAY_PALETTE, &DAY_PALETTE, 1.0),
            DayPeriod::SunsetStart => (
                &DAY_PALETTE,
                &SUNX_PALETTE,
                (t - day.sun_set_start) / (day.sun_set_peak - day.sun_set_start),
            ),
            DayPeriod::SunsetEnd => (
                &SUNX_PALETTE,
                &NIGHT_PALETTE,
                (t - day.sun_set_peak) / (day.sun_set_end - day.sun_set_peak),
            ),
            DayPeriod::Night => {
                let interval = 86_400_000.0 - (day.sun_set_end - day.sun_rise_start);
                let l = if t < day.sun_set_end {
                    (t + (86_400_000.0 - day.sun_set_end)) / interval
                } else {
                    (t - day.sun_set_end) / interval
                };
                (&NIGHT_PALETTE, &NIGHT_PALETTE, l)
            }
        };
        let palette_lerp = palette_lerp_f64 as f32;

        let queued_audio = match day_period {
            DayPeriod::Night | DayPeriod::SunsetEnd | DayPeriod::SunriseStart => {
                Some("bonsai-night.mp3")
            }
            _ => Some("bonsai.mp3"),
        };

        // update clouds
        let mut i = 0;
        while i < self.clouds.len() {
            self.clouds[i].x += self.clouds[i].vx * speed;
            if self.clouds[i].x > w {
                self.clouds.remove(i);
            } else {
                i += 1;
            }
        }
        let first_run = self.clouds.is_empty();
        while self.clouds.len() < MAX_CLOUDS {
            let idx = (self.rng.next_f32() * palette1.clouds.len() as f32).floor() as usize;
            let idx = idx.min(palette1.clouds.len() - 1);
            let vx = self.rng.next_f32() * (MAX_CLOUD_SPEED - MIN_CLOUD_SPEED) + MIN_CLOUD_SPEED;
            let cloud_asset = palette1.clouds[idx];
            self.clouds.push(Cloud {
                idx,
                x: -(cloud_asset.width as f32)
                    + if first_run {
                        (self.rng.next_f32() * w).floor()
                    } else {
                        0.0
                    },
                y: (self.rng.next_f32() * (h - cloud_asset.height as f32) - 3.0).floor(),
                vx,
            });
        }

        // update foliage flicker
        let mut i = 0;
        while i < self.foliage_flicker.len() {
            self.foliage_flicker[i].ttl -= speed;
            if self.foliage_flicker[i].ttl <= 0.0 {
                self.foliage_flicker.remove(i);
            } else {
                i += 1;
            }
        }
        let foliage = &CHERRY_BLOSSOM_FOLIAGE;
        if self.foliage_flicker.len() < FOLIAGE_ADJUSTMENTS {
            let additions = FOLIAGE_ADJUSTMENTS - self.foliage_flicker.len();
            for _ in 0..additions {
                let x = (self.rng.next_f32() * (foliage.width - 1) as f32).floor() as usize;
                let y = (self.rng.next_f32() * (foliage.height - 1) as f32).floor() as usize;
                let idx = (y * foliage.width + x) * 4;
                let mut fc = Rgba::new(
                    foliage.data[idx] as f32,
                    foliage.data[idx + 1] as f32,
                    foliage.data[idx + 2] as f32,
                    foliage.data[idx + 3] as f32,
                );
                if fc.a > 0.0 {
                    if fc.equals_u8(DAY_PALETTE.foliage_dark) {
                        fc = palette1.foliage_mid.lerp(palette2.foliage_mid, palette_lerp);
                    } else if fc.equals_u8(DAY_PALETTE.foliage_mid) {
                        fc = palette1
                            .foliage_light
                            .lerp(palette2.foliage_light, palette_lerp);
                    } else if fc.equals_u8(DAY_PALETTE.foliage_light) {
                        fc = if self.rng.next_f32() < 0.5 {
                            palette1.foliage_mid.lerp(palette2.foliage_mid, palette_lerp)
                        } else {
                            Rgba::new(0.0, 0.0, 0.0, 0.0)
                        };
                    }
                    self.foliage_flicker.push(Flicker {
                        x: self.cx - foliage.width as f32 / 2.0 + x as f32,
                        y: y as f32 + 1.0,
                        ttl: (self.rng.next_f32() * (MAX_FOLIAGE_TTL - MIN_FOLIAGE_TTL)
                            + MIN_FOLIAGE_TTL)
                            .floor(),
                        color: fc,
                    });
                }
            }
        }

        // update attractors
        for a in &mut self.attractors {
            a.x += a.dx * speed;
            if a.x > self.grid.res_x as f32 {
                a.x = 0.0;
                a.y = self.rng.next_f32() * FLOW_GRID_RESOLUTION as f32;
            }
        }
        let attractors = &self.attractors;
        self.grid.map(|x, y, v| {
            v.y = 1.0;
            v.x = PARTICLE_MIN_X;
            for a in attractors {
                let dist = Vec2::new(a.x - x, a.y - y).length();
                if dist != 0.0 {
                    let scaled = dist.min(a.max_distance) / a.max_distance;
                    v.x += (1.0 - scaled) * a.strength;
                }
            }
            v.normalize();
        });

        // update particles
        let mut i = 0;
        while i < self.particles.len() {
            let p = &self.particles[i];
            if p.y < 0.0 || p.y >= h || p.x < 0.0 || p.x >= w {
                self.particles.remove(i);
            } else {
                i += 1;
            }
        }
        if self.particles.len() < MAX_PARTICLES {
            let additions = MAX_PARTICLES - self.particles.len();
            for _ in 0..additions {
                let x = (self.rng.next_f32() * (foliage.width - 1) as f32).floor() as usize;
                let y = (self.rng.next_f32() * (foliage.height - 1) as f32).floor() as usize;
                let idx = (y * foliage.width + x) * 4;
                if foliage.data[idx + 3] > 0 {
                    let mut c = palette1
                        .foliage_mid
                        .lerp(palette2.foliage_mid, palette_lerp)
                        .lerp(
                            palette1
                                .foliage_light
                                .lerp(palette2.foliage_light, palette_lerp),
                            self.rng.next_f32(),
                        );
                    c.a = 200.0;
                    self.particles.push(Particle {
                        x: self.cx - foliage.width as f32 / 2.0 + x as f32,
                        y: y as f32 + 1.0,
                        color: c,
                    });
                }
            }
        }

        bb.clear();

        // draw background sky gradient
        let sky_bottom = palette1.sky_bottom.lerp(palette2.sky_bottom, palette_lerp);
        let sky_top = palette1.sky_top.lerp(palette2.sky_top, palette_lerp);
        for y in 0..self.height {
            let c = sky_bottom.lerp(sky_top, 1.0 - (y + 1) as f32 / h);
            bb.fg_color(c).draw_line(0.0, y as f32, w, y as f32);
        }

        // stars
        if palette1.is_night || palette2.is_night {
            if self.stars.is_empty() {
                for _ in 0..MAX_STARS {
                    let r = self.rng.next_f32();
                    self.stars.push(Star {
                        x: (self.rng.next_f32() * (w - 1.0)).floor(),
                        y: (r * r * (h - 1.0)).floor(),
                        color: Rgba::new(3.0, 15.0, 31.0, 64.0).lerp(
                            Rgba::new(38.0, 49.0, 58.0, 128.0),
                            self.rng.next_f32(),
                        ),
                    });
                }
            }
            bb.blend_mode(BlendMode::AlphaAdditive(1.0));
            for star in &self.stars {
                let sky_px = bb.get_pixel(star.x, star.y);
                if star.color.luminance() > sky_px.luminance() {
                    bb.fg_color(star.color).set_pixel(star.x, star.y);
                }
            }
        }

        // moon
        if palette1.is_night && palette2.is_night {
            let mcx = MOON.width as f32 / 2.0;
            let mcy = MOON.height as f32 / 2.0;
            let r2 = mcx * mcx;
            let moon_x = (mcx + self.cx + 5.0 + (palette_lerp * 3.0).powi(2) * self.cx).round();
            let moon_y = (mcy + h - h * palette_lerp * 3.0).round();
            bb.blend_mode(BlendMode::MoonPhase {
                blend_op: 1.0,
                moon_x,
                moon_y,
                r2,
                phase,
            })
            .draw_asset(moon_x - mcx, moon_y - mcy, &MOON);
        }

        let blend_second = palette1.id != palette2.id && palette_lerp > 0.0;

        // clouds
        bb.blend_mode(BlendMode::Alpha(1.0));
        for cloud in &self.clouds {
            bb.draw_asset(cloud.x, cloud.y, palette1.clouds[cloud.idx]);
            if blend_second {
                bb.blend_mode(BlendMode::Alpha(palette_lerp))
                    .draw_asset(cloud.x, cloud.y, palette2.clouds[cloud.idx])
                    .blend_mode(BlendMode::Alpha(1.0));
            }
        }

        // background asset
        bb.draw_asset(0.0, 0.0, palette1.background);
        if blend_second {
            bb.blend_mode(BlendMode::Alpha(palette_lerp))
                .draw_asset(0.0, 0.0, palette2.background)
                .blend_mode(BlendMode::Alpha(1.0));
        }

        // foliage
        let fx = self.cx - foliage.width as f32 / 2.0;
        bb.draw_asset(fx, 1.0, palette1.foliage);
        if blend_second {
            bb.blend_mode(BlendMode::Alpha(palette_lerp))
                .draw_asset(fx, 1.0, palette2.foliage)
                .blend_mode(BlendMode::Alpha(1.0));
        }
        for f in &self.foliage_flicker {
            bb.fg_color(f.color).set_pixel(f.x, f.y);
        }

        // particles
        for p in &mut self.particles {
            let vec = self.grid.get_vector(p.x, p.y);
            p.y += vec.y * PARTICLE_FALL_SPEED * speed;
            p.x += vec.x * PARTICLE_FALL_SPEED * speed;
            bb.fg_color(p.color).set_pixel(p.x.floor(), p.y.floor());
        }

        queued_audio
    }
}
