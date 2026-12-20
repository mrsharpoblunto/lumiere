use crate::assets::*;
use crate::backbuffer::{Backbuffer, BlendMode};
use crate::flow_grid::FlowGrid;
use crate::helpers::{Rgba, Rng, Vec2};
use crate::suncalc::{get_day_period, get_times, local_day_and_midnight, DayPeriod, SunInfo};
use crate::viz::{DebugParamInfo, DebugParamKind, FrameContext, Visualization};

const SNOW_SPAWN_RATE: f32 = 0.08;
const SNOW_FALL_SPEED: f32 = 0.03;
const SNOW_PARTICLE_MIN_X: f32 = 0.2;

const SNOW_GRID_RESOLUTION: usize = 8;
const SNOW_ATTRACTOR_DISTANCE: f32 = 8.0;
const SNOW_ATTRACTOR_STRENGTH: f32 = 0.7;
const SNOW_ATTRACTOR_MIN_VELOCITY: f32 = 0.02;
const SNOW_ATTRACTOR_MAX_VELOCITY: f32 = 0.04;

const MAX_STARS: usize = 96;

const SMOKE_EMIT_INTERVAL: u64 = 60;
const SMOKE_RISE_SPEED: f32 = 0.04;
const SMOKE_INITIAL_SIZE: f32 = 2.0;
const SMOKE_TTL: f32 = 240.0;

const AURORA_CONTROL_POINTS: usize = 7;
const AURORA_SAMPLES: usize = 16;
const AURORA_FALLOFF_UP: f32 = 12.0;
const AURORA_FALLOFF_DOWN: f32 = 12.0;
const AURORA_MAX_INTENSITY: f32 = 0.7;
const AURORA_DRIFT_SPEED: f64 = 0.001;
const AURORA_REGION_BOTTOM: usize = 26;

const BASE_FRAME_TIME: f32 = 16.0;

#[inline]
fn catmull_rom_segment(p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2, t: f32) -> Vec2 {
    let t2 = t * t;
    let t3 = t2 * t;
    Vec2::new(
        0.5 * (2.0 * p1.x
            + (-p0.x + p2.x) * t
            + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2
            + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3),
        0.5 * (2.0 * p1.y
            + (-p0.y + p2.y) * t
            + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2
            + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3),
    )
}

#[derive(Clone, Copy)]
struct CurveSample {
    x: f32,
    y: f32,
}

fn sample_spline(points: &[Vec2; AURORA_CONTROL_POINTS]) -> [CurveSample; AURORA_SAMPLES + 1] {
    let n = AURORA_CONTROL_POINTS;
    let segments = (n - 1) as f32;
    let mut samples = [CurveSample { x: 0.0, y: 0.0 }; AURORA_SAMPLES + 1];
    for si in 0..=AURORA_SAMPLES {
        let global_t = si as f32 / AURORA_SAMPLES as f32;
        let scaled = global_t * segments;
        let seg = (scaled.floor() as usize).min(n - 2);
        let local_t = scaled - seg as f32;
        let p0 = points[seg.saturating_sub(1)];
        let p1 = points[seg];
        let p2 = points[(seg + 1).min(n - 1)];
        let p3 = points[(seg + 2).min(n - 1)];
        let pt = catmull_rom_segment(p0, p1, p2, p3, local_t);
        samples[si] = CurveSample { x: pt.x, y: pt.y };
    }
    samples
}

#[inline]
fn curve_y_at_x(px: f32, samples: &[CurveSample; AURORA_SAMPLES + 1]) -> f32 {
    if px <= samples[0].x {
        return samples[0].y;
    }
    let last = samples[AURORA_SAMPLES];
    if px >= last.x {
        return last.y;
    }
    for i in 0..AURORA_SAMPLES {
        let a = samples[i];
        let b = samples[i + 1];
        if px >= a.x && px <= b.x {
            let f = (px - a.x) / (b.x - a.x);
            return a.y + (b.y - a.y) * f;
        }
    }
    last.y
}

#[inline]
fn hash2d(x: i32, y: i32) -> f32 {
    let mut n = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263));
    n = ((n >> 13) ^ n).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0x7fff_ffff) as f32 * (1.0 / 2_147_483_647.0)
}

#[inline]
fn hash3d(x: i32, y: i32, z: i32) -> f32 {
    let mut n = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263))
        .wrapping_add(z.wrapping_mul(1_440_670_441));
    n = ((n >> 13) ^ n).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0x7fff_ffff) as f32 * (1.0 / 2_147_483_647.0)
}

#[inline]
fn value_noise_2d(x: f32, y: f32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let n00 = hash2d(ix, iy);
    let n10 = hash2d(ix + 1, iy);
    let n01 = hash2d(ix, iy + 1);
    let n11 = hash2d(ix + 1, iy + 1);
    n00 * (1.0 - sx) * (1.0 - sy)
        + n10 * sx * (1.0 - sy)
        + n01 * (1.0 - sx) * sy
        + n11 * sx * sy
}

#[inline]
fn value_noise_3d(x: f32, y: f32, z: f32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let iz = z.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let fz = z - iz as f32;
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let sz = fz * fz * (3.0 - 2.0 * fz);
    let n000 = hash3d(ix, iy, iz);
    let n100 = hash3d(ix + 1, iy, iz);
    let n010 = hash3d(ix, iy + 1, iz);
    let n110 = hash3d(ix + 1, iy + 1, iz);
    let n001 = hash3d(ix, iy, iz + 1);
    let n101 = hash3d(ix + 1, iy, iz + 1);
    let n011 = hash3d(ix, iy + 1, iz + 1);
    let n111 = hash3d(ix + 1, iy + 1, iz + 1);
    n000 * (1.0 - sx) * (1.0 - sy) * (1.0 - sz)
        + n100 * sx * (1.0 - sy) * (1.0 - sz)
        + n010 * (1.0 - sx) * sy * (1.0 - sz)
        + n110 * sx * sy * (1.0 - sz)
        + n001 * (1.0 - sx) * (1.0 - sy) * sz
        + n101 * sx * (1.0 - sy) * sz
        + n011 * (1.0 - sx) * sy * sz
        + n111 * sx * sy * sz
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let v = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    v * v * (3.0 - 2.0 * v)
}

/// Pre-wrapped per-frame aurora time parameters computed once in f64 so f32
/// per-pixel noise retains full sub-millisecond smoothness at large Unix timestamps.
struct AuroraTimes {
    s1: f32,
    s2: f32,
    s3: f32,
    g1: f32,
    g2: f32,
    c1: f32,
    c2: f32,
}

impl AuroraTimes {
    fn from_unix_ms(t: f64) -> Self {
        // Wrap at 4096.0 (exact power of 2 in value noise lattice space) to keep f32 precision high.
        const WRAP: f64 = 4096.0;
        Self {
            s1: ((t * 0.00004) % WRAP) as f32,
            s2: ((t * 0.00003) % WRAP) as f32,
            s3: ((t * 0.00002) % WRAP) as f32,
            g1: ((t * 0.00003) % WRAP) as f32,
            g2: ((t * 0.00005) % WRAP) as f32,
            c1: ((t * 0.00012) % WRAP) as f32,
            c2: ((t * 0.00012 * 0.6) % WRAP) as f32,
        }
    }
}

#[inline]
fn aurora_shimmer(px: f32, curve_y: f32, at: &AuroraTimes) -> f32 {
    let n1 = value_noise_2d(px * 0.35 + at.s1 * 0.7, curve_y * 0.6 - at.s1 * 1.1);
    let n2 = value_noise_2d(px * 0.7 - at.s2 * 0.9, curve_y * 0.4 + at.s2 * 0.6);
    let n3 = value_noise_2d(px * 0.1 + at.s3 * 1.2, curve_y * 0.15 - at.s3 * 0.7);
    let detail = n1 * 0.4 + n2 * 0.2;
    let broad = 0.15 + n3 * 0.85;
    (0.15 + 0.85 * detail) * broad
}

#[inline]
fn color_gradient_noise(px: f32, curve_y: f32, at: &AuroraTimes) -> f32 {
    let n1 = value_noise_2d(px * 0.4 + at.g1 * 1.3, curve_y * 0.08 - at.g1 * 0.3);
    let n2 = value_noise_2d(px * 0.18 - at.g2 * 0.6, curve_y * 0.04 + at.g2 * 0.4);
    let n3 = value_noise_2d(px * 0.8 + at.g1 * 0.4, curve_y * 0.06 + at.g2 * 0.2);
    (n1 - 0.5) * 0.5 + (n2 - 0.5) * 0.4 + (n3 - 0.5) * 0.2
}

#[inline]
fn color_cycle_noise(px: f32, at: &AuroraTimes) -> f32 {
    let n1 = value_noise_3d(px * 0.25, 0.0, at.c1);
    let n2 = value_noise_3d(px * 0.1, 5.7, at.c2);
    let raw = n1 * 0.6 + n2 * 0.4;
    smoothstep(0.2, 0.8, raw)
}

struct SnowAttractor {
    x: f32,
    y: f32,
    dx: f32,
    strength: f32,
    max_distance: f32,
}

struct SnowParticle {
    x: f32,
    y: f32,
    color: Rgba,
}

struct SmokeParticle {
    x: f32,
    y: f32,
    age: f32,
    ttl: f32,
}

struct Star {
    x: f32,
    y: f32,
    color: Rgba,
}

struct Osc {
    phase: f64,
    freq: f64,
    amp: f32,
}

struct AuroraControlPoint {
    base_y: f32,
    oscillations: [Osc; 3],
}

#[derive(Clone, Copy)]
struct SkyPalette {
    top: Rgba,
    bottom: Rgba,
}

const DAY_SKY: SkyPalette = SkyPalette {
    top: Rgba::new(110.0, 170.0, 220.0, 255.0),
    bottom: Rgba::new(180.0, 210.0, 235.0, 255.0),
};
const SUNSET_SKY: SkyPalette = SkyPalette {
    top: Rgba::new(40.0, 50.0, 100.0, 255.0),
    bottom: Rgba::new(230.0, 100.0, 40.0, 255.0),
};
const NIGHT_SKY: SkyPalette = SkyPalette {
    top: Rgba::new(8.0, 15.0, 45.0, 255.0),
    bottom: Rgba::new(15.0, 30.0, 70.0, 255.0),
};

const DAY_SNOW: Rgba = Rgba::new(230.0, 235.0, 245.0, 150.0);
const SUNSET_SNOW: Rgba = Rgba::new(240.0, 170.0, 180.0, 150.0);
const NIGHT_SNOW: Rgba = Rgba::new(50.0, 60.0, 90.0, 150.0);

pub struct SnowyCabin {
    width: usize,
    height: usize,
    snow_grid: FlowGrid,
    snow_attractors: [SnowAttractor; 2],
    snow_particles: Vec<SnowParticle>,
    stars: Vec<Star>,
    smoke_particles: Vec<SmokeParticle>,
    smoke_frame_count: u64,
    aurora_points: [AuroraControlPoint; AURORA_CONTROL_POINTS],
    aurora_hue_offset: f64,
    aurora_hue_drift: f64,
    prev_local_day: Option<i64>,
    prev_lat: f64,
    prev_lon: f64,
    day: Option<SunInfo>,
    debug_time_of_day: f64,
    rng: Rng,
}

impl SnowyCabin {
    pub fn new(width: usize, height: usize, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let mk_att = |rng: &mut Rng| SnowAttractor {
            x: rng.next_f32() * SNOW_GRID_RESOLUTION as f32,
            y: rng.next_f32() * SNOW_GRID_RESOLUTION as f32,
            dx: rng.next_f32() * (SNOW_ATTRACTOR_MAX_VELOCITY - SNOW_ATTRACTOR_MIN_VELOCITY)
                + SNOW_ATTRACTOR_MIN_VELOCITY,
            strength: SNOW_ATTRACTOR_STRENGTH,
            max_distance: SNOW_ATTRACTOR_DISTANCE,
        };
        let a0 = mk_att(&mut rng);
        let a1 = mk_att(&mut rng);

        let aurora_points = std::array::from_fn(|i| {
            let f = i as f32 / (AURORA_CONTROL_POINTS - 1) as f32;
            let edge_factor = 1.0 - (f - 0.5).abs() * 1.2;
            let oscillations = std::array::from_fn(|_| Osc {
                phase: rng.next_f32() as f64 * std::f64::consts::TAU,
                freq: AURORA_DRIFT_SPEED * (0.6 + rng.next_f32() as f64 * 1.2),
                amp: (0.5 + rng.next_f32() * 1.5) * edge_factor,
            });
            AuroraControlPoint {
                base_y: 4.0
                    + rng.next_f32() * 4.0 * edge_factor
                    + (f * std::f32::consts::PI).sin() * 3.0,
                oscillations,
            }
        });

        let aurora_hue_offset = rng.next_f32() as f64;
        let aurora_hue_drift = 0.00005 + rng.next_f32() as f64 * 0.0001;

        Self {
            width,
            height,
            snow_grid: FlowGrid::new(width, height, SNOW_GRID_RESOLUTION, SNOW_GRID_RESOLUTION),
            snow_attractors: [a0, a1],
            snow_particles: Vec::new(),
            stars: Vec::with_capacity(MAX_STARS),
            smoke_particles: Vec::new(),
            smoke_frame_count: 0,
            aurora_points,
            aurora_hue_offset,
            aurora_hue_drift,
            prev_local_day: None,
            prev_lat: f64::NAN,
            prev_lon: f64::NAN,
            day: None,
            debug_time_of_day: -1.0,
            rng,
        }
    }
}

impl Visualization for SnowyCabin {
    fn name(&self) -> &'static str {
        "Snowy Cabin"
    }

    fn audio(&self) -> Option<&'static str> {
        None
    }

    fn volume(&self) -> u8 {
        12
    }

    fn debug_params(&self) -> Vec<DebugParamInfo> {
        vec![DebugParamInfo {
            name: "timeOfDay",
            kind: DebugParamKind::Time,
            value: self.debug_time_of_day,
        }]
    }

    fn set_debug_param(&mut self, name: &str, value: f64) {
        if name == "timeOfDay" {
            self.debug_time_of_day = value;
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

        let Some(day) = self.day else {
            return None;
        };

        let day_period = get_day_period(t, &day);
        let (
            scene1,
            scene2,
            same_scene,
            snow1,
            snow2,
            sky1,
            sky2,
            palette_lerp_f64,
            is_night_1,
            is_night_2,
        ) = match day_period {
            DayPeriod::SunriseStart => (
                &SNOWY_CABIN_NIGHT,
                &SNOWY_CABIN_SUNSET,
                false,
                NIGHT_SNOW,
                SUNSET_SNOW,
                NIGHT_SKY,
                SUNSET_SKY,
                (t - day.sun_rise_start) / (day.sun_rise_peak - day.sun_rise_start),
                true,
                false,
            ),
            DayPeriod::SunriseEnd => (
                &SNOWY_CABIN_SUNSET,
                &SNOWY_CABIN,
                false,
                SUNSET_SNOW,
                DAY_SNOW,
                SUNSET_SKY,
                DAY_SKY,
                (t - day.sun_rise_peak) / (day.sun_rise_end - day.sun_rise_peak),
                false,
                false,
            ),
            DayPeriod::Day => (
                &SNOWY_CABIN,
                &SNOWY_CABIN,
                true,
                DAY_SNOW,
                DAY_SNOW,
                DAY_SKY,
                DAY_SKY,
                0.0,
                false,
                false,
            ),
            DayPeriod::SunsetStart => (
                &SNOWY_CABIN,
                &SNOWY_CABIN_SUNSET,
                false,
                DAY_SNOW,
                SUNSET_SNOW,
                DAY_SKY,
                SUNSET_SKY,
                (t - day.sun_set_start) / (day.sun_set_peak - day.sun_set_start),
                false,
                false,
            ),
            DayPeriod::SunsetEnd => (
                &SNOWY_CABIN_SUNSET,
                &SNOWY_CABIN_NIGHT,
                false,
                SUNSET_SNOW,
                NIGHT_SNOW,
                SUNSET_SKY,
                NIGHT_SKY,
                (t - day.sun_set_peak) / (day.sun_set_end - day.sun_set_peak),
                false,
                true,
            ),
            DayPeriod::Night => {
                let interval = 86_400_000.0 - (day.sun_set_end - day.sun_rise_start);
                let l = if t < day.sun_set_end {
                    (t + (86_400_000.0 - day.sun_set_end)) / interval
                } else {
                    (t - day.sun_set_end) / interval
                };
                (
                    &SNOWY_CABIN_NIGHT,
                    &SNOWY_CABIN_NIGHT,
                    true,
                    NIGHT_SNOW,
                    NIGHT_SNOW,
                    NIGHT_SKY,
                    NIGHT_SKY,
                    l,
                    true,
                    true,
                )
            }
        };
        let palette_lerp = palette_lerp_f64 as f32;

        // Update snow attractors
        for a in &mut self.snow_attractors {
            a.x += a.dx * speed;
            if a.x > self.snow_grid.res_x as f32 {
                a.x = 0.0;
                a.y = self.rng.next_f32() * SNOW_GRID_RESOLUTION as f32;
            }
        }
        let attractors = &self.snow_attractors;
        self.snow_grid.map(|x, y, v| {
            v.y = 1.0;
            v.x = SNOW_PARTICLE_MIN_X;
            for a in attractors {
                let dist = Vec2::new(a.x - x, a.y - y).length();
                if dist != 0.0 {
                    let scaled = dist.min(a.max_distance) / a.max_distance;
                    v.x += (1.0 - scaled) * a.strength;
                }
            }
            v.normalize();
        });

        let mut i = 0;
        while i < self.snow_particles.len() {
            let p = &self.snow_particles[i];
            if p.y >= h || p.x < 0.0 || p.x >= w {
                self.snow_particles.swap_remove(i);
            } else {
                i += 1;
            }
        }
        if self.rng.next_f32() < SNOW_SPAWN_RATE * speed {
            let edge = self.rng.next_f32();
            let (sx, sy) = if edge < 0.7 {
                (self.rng.next_f32() * w, -self.rng.next_f32() * 4.0)
            } else if edge < 0.85 {
                (0.0, self.rng.next_f32() * h)
            } else {
                (w - 1.0, self.rng.next_f32() * h)
            };
            self.snow_particles.push(SnowParticle {
                x: sx,
                y: sy,
                color: snow1.lerp(snow2, palette_lerp).lerp(
                    Rgba::new(255.0, 255.0, 255.0, 200.0),
                    self.rng.next_f32() * 0.3,
                ),
            });
        }

        // Update smoke
        let chimney_x = 41.0;
        let chimney_y = 12.0;
        let mut i = 0;
        while i < self.smoke_particles.len() {
            let s = &mut self.smoke_particles[i];
            s.age += speed;
            if s.age >= s.ttl {
                self.smoke_particles.swap_remove(i);
                continue;
            }
            let life = s.age / s.ttl;
            let wind = self
                .snow_grid
                .get_vector(s.x.clamp(0.0, w - 1.0), s.y.clamp(0.0, h - 1.0));
            s.y -= SMOKE_RISE_SPEED * (1.0 - life * 0.5) * speed;
            s.x += wind.x * SNOW_FALL_SPEED * speed;
            i += 1;
        }
        self.smoke_frame_count += 1;
        if self.smoke_frame_count % SMOKE_EMIT_INTERVAL == 0 {
            self.smoke_particles.push(SmokeParticle {
                x: chimney_x + (self.rng.next_f32() - 0.5),
                y: chimney_y,
                age: 0.0,
                ttl: SMOKE_TTL * (0.8 + self.rng.next_f32() * 0.4),
            });
        }

        // === DRAWING ===
        bb.clear();

        let sky_bottom = sky1.bottom.lerp(sky2.bottom, palette_lerp);
        let sky_top = sky1.top.lerp(sky2.top, palette_lerp);
        for y in 0..self.height {
            let sky_t = 1.0 - (y + 1) as f32 / h;
            bb.fg_color(sky_bottom.lerp(sky_top, sky_t))
                .draw_line(0.0, y as f32, w, y as f32);
        }

        // Aurora
        let aurora_alpha = if day_period == DayPeriod::Night {
            let fade_zone = 0.15_f32;
            if palette_lerp < fade_zone {
                palette_lerp / fade_zone
            } else if palette_lerp > 1.0 - fade_zone {
                (1.0 - palette_lerp) / fade_zone
            } else {
                1.0
            }
        } else {
            0.0
        };

        if aurora_alpha > 0.0 {
            let control_points: [Vec2; AURORA_CONTROL_POINTS] = std::array::from_fn(|i| {
                let cp = &self.aurora_points[i];
                let mut y_off = 0.0_f32;
                for osc in &cp.oscillations {
                    let angle = ((t * osc.freq + osc.phase) % std::f64::consts::TAU) as f32;
                    y_off += angle.sin() * osc.amp;
                }
                let x_frac = i as f32 / (AURORA_CONTROL_POINTS - 1) as f32;
                Vec2::new(-2.0 + (w + 4.0) * x_frac, cp.base_y + y_off)
            });
            let frame_samples = sample_spline(&control_points);
            let hue = ((self.aurora_hue_offset + t * self.aurora_hue_drift) % 1.0) as f32;
            let at = AuroraTimes::from_unix_ms(t);

            bb.blend_mode(BlendMode::AlphaAdditive(1.0));
            for px in 0..self.width {
                let pxf = px as f32;
                let curve_y = curve_y_at_x(pxf, &frame_samples);
                let shimmer = aurora_shimmer(pxf, curve_y, &at);
                let color_shift = color_gradient_noise(pxf, curve_y, &at);
                let palette_cycle = color_cycle_noise(pxf, &at);

                for py in 0..AURORA_REGION_BOTTOM {
                    let vert_dist = py as f32 - curve_y;
                    let is_below = vert_dist > 0.0;
                    let abs_dist = vert_dist.abs();
                    let falloff = if is_below {
                        AURORA_FALLOFF_DOWN
                    } else {
                        AURORA_FALLOFF_UP
                    };
                    let intensity = 1.0 - smoothstep(0.0, falloff, abs_dist);
                    if intensity <= 0.0 {
                        continue;
                    }
                    let raw_below = if is_below {
                        (vert_dist / AURORA_FALLOFF_DOWN).min(1.0)
                    } else {
                        0.0
                    };
                    let shifted = (raw_below + color_shift).clamp(0.0, 1.0);
                    let below_factor = shifted + (1.0 - shifted - shifted) * palette_cycle;
                    let color_t = below_factor * below_factor * below_factor;

                    let (r, g, b) = if color_t < 0.4 {
                        let f = color_t / 0.4;
                        (
                            40.0 + (30.0 - 40.0) * f + hue * 30.0,
                            220.0 + (160.0 - 220.0) * f,
                            80.0 + (120.0 - 80.0) * f + hue * 40.0,
                        )
                    } else {
                        let f = (color_t - 0.4) / 0.6;
                        (
                            30.0 + (200.0 - 30.0) * f + hue * 40.0,
                            160.0 + (20.0 - 160.0) * f,
                            120.0 + (100.0 - 120.0) * f,
                        )
                    };

                    let final_i = intensity * shimmer * AURORA_MAX_INTENSITY * aurora_alpha;
                    if final_i > 0.0 {
                        bb.fg_u8(
                            (r * final_i).round().min(255.0) as u8,
                            (g * final_i).round().min(255.0) as u8,
                            (b * final_i).round().min(255.0) as u8,
                            255,
                        );
                        bb.set_pixel_i(px, py);
                    }
                }
            }
        }

        // Stars
        if is_night_1 || is_night_2 {
            if self.stars.is_empty() {
                for _ in 0..MAX_STARS {
                    let r = self.rng.next_f32();
                    self.stars.push(Star {
                        x: (self.rng.next_f32() * (w - 1.0)).floor(),
                        y: (r * r * (h * 0.5)).floor(),
                        color: Rgba::new(3.0, 15.0, 31.0, 54.0).lerp(
                            Rgba::new(38.0, 49.0, 58.0, 112.0),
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
            bb.blend_mode(BlendMode::None);
        }

        // Scene PNG
        bb.blend_mode(BlendMode::Alpha(1.0));
        bb.draw_asset(0.0, 0.0, scene1);
        if !same_scene && palette_lerp > 0.0 {
            bb.blend_mode(BlendMode::Alpha(palette_lerp))
                .draw_asset(0.0, 0.0, scene2)
                .blend_mode(BlendMode::Alpha(1.0));
        }
        bb.blend_mode(BlendMode::None);

        // Chimney smoke
        let smoke_base_alpha = match day_period {
            DayPeriod::Day => 180.0_f32,
            DayPeriod::Night => 80.0_f32,
            _ => 120.0_f32,
        };
        bb.blend_mode(BlendMode::Alpha(1.0));
        for s in &self.smoke_particles {
            let life = s.age / s.ttl;
            let alpha = (smoke_base_alpha * (1.0 - life)).round();
            let size = (SMOKE_INITIAL_SIZE * (1.0 - life)).round().max(1.0);
            let sh = if s.y.round() >= chimney_y { 1.0 } else { size };
            let sx = s.x.round();
            let sy = s.y.round();
            bb.fg_color(Rgba::new(180.0, 180.0, 190.0, alpha))
                .fill(sx, sy, sx + size - 1.0, sy + sh - 1.0);
        }
        bb.blend_mode(BlendMode::None);

        // Snow particles
        bb.blend_mode(BlendMode::Alpha(1.0));
        for p in &mut self.snow_particles {
            let vec = self
                .snow_grid
                .get_vector(p.x.clamp(0.0, w - 1.0), p.y.clamp(0.0, h - 1.0));
            p.y += vec.y * SNOW_FALL_SPEED * speed;
            p.x += vec.x * SNOW_FALL_SPEED * speed;
            bb.fg_color(p.color).set_pixel(p.x.floor(), p.y.floor());
        }
        bb.blend_mode(BlendMode::None);

        Some("winter.mp3")
    }
}
