use crate::backbuffer::{Backbuffer, BlendMode};
use crate::flow_grid::FlowGrid;
use crate::helpers::{lerp_f32, Rgba, Rng, Vec2};
use crate::viz::{FrameContext, Visualization};

const MAX_PARTICLES: usize = 128;
const MAX_SIZE: f32 = 12.0;
const MIN_SIZE: f32 = 1.0;
const FLOW_GRID_RESOLUTION: usize = 8;
const MAX_ATTRACTOR_DISTANCE: f32 = 6.0;
const ATTRACTOR_STRENGTH: f32 = 40.0;
const ATTRACTOR_JITTER: f32 = 0.01;
const BASE_FRAME_TIME: f32 = 16.0;

struct Particle {
    x: f32,
    y: f32,
    age: f32,
    ttl: f32,
    size: f32,
    bright: [f32; 3],
    dim: [f32; 3],
}

impl Particle {
    fn reset(&mut self, rng: &mut Rng) {
        self.x = rng.next_f32() * 63.0;
        self.y = 31.0;
        self.ttl = rng.next_f32() * 32.0;
        self.bright = [
            0.75 + rng.next_f32() * 0.25,
            0.15 + rng.next_f32() * 0.25,
            0.025 + rng.next_f32() * 0.125,
        ];
        self.dim = [0.0, 0.0, 0.0];
        self.size = MIN_SIZE + rng.next_f32() * (MAX_SIZE - MIN_SIZE);
        self.age = 0.0;
    }
}

struct Attractor {
    x: f32,
    y: f32,
    dx: f32,
    strength: f32,
    max_distance: f32,
}

pub struct Fire {
    width: usize,
    height: usize,
    particles: Vec<Particle>,
    grid: FlowGrid,
    attractors: [Attractor; 2],
    rng: Rng,
}

impl Fire {
    pub fn new(width: usize, height: usize, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let mut particles = Vec::with_capacity(MAX_PARTICLES);
        for _ in 0..MAX_PARTICLES {
            let mut p = Particle {
                x: 0.0,
                y: 0.0,
                age: 0.0,
                ttl: 0.0,
                size: 0.0,
                bright: [0.0; 3],
                dim: [0.0; 3],
            };
            p.reset(&mut rng);
            particles.push(p);
        }
        let attractors = [
            Attractor {
                x: 0.0,
                y: -1.0,
                dx: rng.next_f32() * 0.04 - 0.02,
                strength: ATTRACTOR_STRENGTH,
                max_distance: MAX_ATTRACTOR_DISTANCE,
            },
            Attractor {
                x: (FLOW_GRID_RESOLUTION - 1) as f32,
                y: -1.0,
                dx: rng.next_f32() * 0.04 - 0.02,
                strength: ATTRACTOR_STRENGTH,
                max_distance: MAX_ATTRACTOR_DISTANCE,
            },
        ];
        Self {
            width,
            height,
            particles,
            grid: FlowGrid::new(width, height, FLOW_GRID_RESOLUTION, FLOW_GRID_RESOLUTION),
            attractors,
            rng,
        }
    }
}

impl Visualization for Fire {
    fn name(&self) -> &'static str {
        "Fire"
    }

    fn audio(&self) -> Option<&'static str> {
        Some("fire.mp3")
    }

    fn volume(&self) -> u8 {
        30
    }

    fn run(&mut self, backbuffer: &mut Backbuffer, ctx: &FrameContext) -> Option<&'static str> {
        let speed = ctx.dt_ms as f32 / BASE_FRAME_TIME;
        for a in &mut self.attractors {
            a.x += a.dx * speed;
            if self.rng.next_f32() < ATTRACTOR_JITTER {
                a.dx *= -1.0;
            }
            if a.x > (self.grid.res_x - 1) as f32 {
                a.dx = -a.dx.abs();
            }
            if a.x < 0.0 {
                a.dx = a.dx.abs();
            }
        }

        let attractors = &self.attractors;
        self.grid.map(|x, y, v| {
            v.y = -1.0;
            v.x = 0.0;
            for a in attractors {
                let mut dir = Vec2::new(a.x - x, a.y - y);
                let dist = dir.length();
                if dist != 0.0 {
                    dir.x /= dist;
                    dir.y /= dist;
                    let scaled = dist.min(a.max_distance) / a.max_distance;
                    v.x += dir.x * (1.0 - scaled) * a.strength;
                    v.y += dir.y * (1.0 - scaled) * a.strength;
                }
            }
            v.normalize();
        });

        backbuffer.clear();

        let h_denom = (self.height - 1) as f32;
        for i in (0..self.height).rev() {
            let f = i as f32 / h_denom;
            let c = Rgba::new(f.powi(6) * 255.0, (f * 0.25).powi(6) * 255.0, 0.0, 255.0);
            backbuffer
                .fg_color(c)
                .draw_line(0.0, i as f32, (self.width - 1) as f32, i as f32);
        }

        backbuffer.blend_mode(BlendMode::AlphaAdditive(1.0));
        for p in &mut self.particles {
            p.age += speed;
            if p.age >= p.ttl {
                p.reset(&mut self.rng);
            }
            let vec = self.grid.get_vector(p.x, p.y);
            p.y += vec.y * speed;
            p.x += vec.x * speed;

            let l = 1.0 - p.age / p.ttl;
            let size = p.size * l * 0.5;
            let color = Rgba::new(
                lerp_f32(p.dim[0], p.bright[0], l) * 255.0,
                lerp_f32(p.dim[1], p.bright[1], l) * 255.0,
                lerp_f32(p.dim[2], p.bright[2], l) * 255.0,
                128.0,
            );
            backbuffer
                .fg_color(color)
                .fill(p.x - size, p.y - size, p.x + size, p.y + size);
        }

        None
    }
}
