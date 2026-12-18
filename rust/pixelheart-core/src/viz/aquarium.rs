use crate::backbuffer::{Backbuffer, BlendMode};
use crate::flow_grid::FlowGrid;
use crate::helpers::{Rgba, Rng, Vec2};
use crate::viz::{FrameContext, Visualization};

const FLOOR_LAYERS: usize = 8;
const SAND_BASE: Rgba = Rgba::new(128.0, 128.0, 64.0, 255.0);
const SAND_DARK: Rgba = Rgba::new(64.0, 64.0, 16.0, 255.0);
const SAND_TEXTURE_DENSITY: usize = 5;
const KELP: Rgba = Rgba::new(0.0, 102.0, 0.0, 255.0);
const KELP_DENSITY: usize = 4;
const WATER: Rgba = Rgba::new(0.0, 16.0, 96.0, 255.0);
const WATER_BASE: Rgba = Rgba::new(0.0, 32.0, 64.0, 255.0);
const WHITE: Rgba = Rgba::new(255.0, 255.0, 255.0, 255.0);
const BLACK: Rgba = Rgba::new(0.0, 0.0, 0.0, 255.0);
const FISH_COUNT: usize = 2;
const FISH_VELOCITY: f32 = 10.0;
const FLOW_GRID_RESOLUTION: usize = 8;
const BUBBLE_DENSITY: usize = 1;
const BUBBLE_RISING_SPEED: f32 = 0.4;
const MAX_WAVE_DEPTH: f32 = 6.0;
const WAVE_STRENGTH: f32 = 0.6;
const WAVE_SPEED: f32 = 0.06;
const ITERATIONS: usize = 1;
const BASE_FRAME_TIME: f32 = 16.0;

struct MovableBase {
    x: f32,
    y: f32,
    xo: f32,
    yo: f32,
    vx: f32,
    vy: f32,
    x_offset: f32,
    y_offset: f32,
    width: f32,
    height: f32,
}

impl MovableBase {
    fn new(top: f32, left: f32, bottom: f32, right: f32) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            xo: 1.0,
            yo: 1.0,
            vx: 0.0,
            vy: 0.0,
            x_offset: left,
            y_offset: top,
            width: right - left,
            height: bottom - top,
        }
    }

    #[inline]
    fn px(&self, x: f32) -> f32 {
        self.x + x * self.xo
    }

    #[inline]
    fn py(&self, y: f32) -> f32 {
        self.y + y * self.yo
    }

    fn move_position(&mut self, dt: f32) {
        self.x += self.xo * self.vx * (dt / 1000.0);
        self.y += self.yo * self.vy * (dt / 1000.0);
    }

    fn bounding_rect(&self) -> (f32, f32, f32, f32) {
        let top = if self.yo >= 0.0 {
            self.y + self.y_offset
        } else {
            self.y - self.y_offset - self.height
        };
        let left = if self.xo >= 0.0 {
            self.x + self.x_offset
        } else {
            self.x - self.x_offset - self.width
        };
        let bottom = if self.yo >= 0.0 {
            self.y + self.y_offset + self.height
        } else {
            self.y - self.y_offset
        };
        let right = if self.xo >= 0.0 {
            self.x + self.x_offset + self.width
        } else {
            self.x - self.x_offset
        };
        (top, left, bottom, right)
    }
}

enum FishKind {
    Arawana {
        main: Rgba,
        bright: Rgba,
        dark: Rgba,
        fin: Rgba,
    },
    Puffer {
        puffed: bool,
        main: Rgba,
        bright: Rgba,
        dark: Rgba,
    },
    Sun {
        main: Rgba,
        bright: Rgba,
        dark: Rgba,
        fin: Rgba,
    },
}

struct Fish {
    base: MovableBase,
    kind: FishKind,
}

impl Fish {
    fn draw(&mut self, bb: &mut Backbuffer, rng: &mut Rng) {
        let b = &mut self.base;
        match &mut self.kind {
            FishKind::Arawana {
                main,
                bright,
                dark,
                fin,
            } => {
                bb.fg_color(*bright)
                    .draw_line(b.px(-8.0), b.py(-5.0), b.px(15.0), b.py(-5.0))
                    .fg_color(*main)
                    .fill(b.px(-7.0), b.py(-4.0), b.px(9.0), b.py(4.0))
                    .fill(b.px(10.0), b.py(-4.0), b.px(14.0), b.py(-2.0))
                    .fill(b.px(10.0), b.py(-2.0), b.px(13.0), b.py(0.0))
                    .fill(b.px(10.0), b.py(0.0), b.px(12.0), b.py(2.0))
                    .draw_line(b.px(10.0), b.py(3.0), b.px(11.0), b.py(3.0))
                    .set_pixel(b.px(10.0), b.py(4.0))
                    .draw_line(b.px(-17.0), b.py(0.0), b.px(-8.0), b.py(0.0))
                    .draw_line(b.px(-15.0), b.py(-1.0), b.px(-8.0), b.py(-1.0))
                    .draw_line(b.px(-13.0), b.py(-2.0), b.px(-8.0), b.py(-2.0))
                    .draw_line(b.px(-11.0), b.py(-3.0), b.px(-8.0), b.py(-3.0))
                    .draw_line(b.px(-9.0), b.py(-4.0), b.px(-8.0), b.py(-4.0))
                    .draw_line(b.px(-15.0), b.py(1.0), b.px(-8.0), b.py(1.0))
                    .draw_line(b.px(-13.0), b.py(2.0), b.px(-8.0), b.py(2.0))
                    .draw_line(b.px(-11.0), b.py(3.0), b.px(-8.0), b.py(3.0))
                    .draw_line(b.px(-9.0), b.py(4.0), b.px(-8.0), b.py(4.0))
                    .fg_color(*dark)
                    .draw_line(b.px(15.0), b.py(-4.0), b.px(15.0), b.py(-2.0))
                    .draw_line(b.px(15.0), b.py(-2.0), b.px(14.0), b.py(-2.0))
                    .draw_line(b.px(14.0), b.py(-2.0), b.px(14.0), b.py(0.0))
                    .draw_line(b.px(14.0), b.py(0.0), b.px(13.0), b.py(0.0))
                    .draw_line(b.px(13.0), b.py(0.0), b.px(13.0), b.py(2.0))
                    .draw_line(b.px(13.0), b.py(2.0), b.px(12.0), b.py(3.0))
                    .draw_line(b.px(12.0), b.py(3.0), b.px(11.0), b.py(4.0))
                    .draw_line(b.px(11.0), b.py(4.0), b.px(9.0), b.py(5.0))
                    .draw_line(b.px(9.0), b.py(5.0), b.px(-7.0), b.py(5.0))
                    .fg_color(*fin)
                    .draw_line(b.px(-16.0), b.py(-6.0), b.px(-4.0), b.py(-6.0))
                    .draw_line(b.px(-14.0), b.py(-5.0), b.px(-7.0), b.py(-5.0))
                    .draw_line(b.px(-16.0), b.py(6.0), b.px(-4.0), b.py(6.0))
                    .draw_line(b.px(-14.0), b.py(5.0), b.px(-2.0), b.py(5.0))
                    .draw_line(b.px(-22.0), b.py(0.0), b.px(-18.0), b.py(0.0))
                    .draw_line(b.px(-20.0), b.py(-1.0), b.px(-16.0), b.py(-1.0))
                    .draw_line(b.px(-18.0), b.py(-2.0), b.px(-14.0), b.py(-2.0))
                    .draw_line(b.px(-16.0), b.py(-3.0), b.px(-12.0), b.py(-3.0))
                    .draw_line(b.px(-14.0), b.py(-4.0), b.px(-10.0), b.py(-4.0))
                    .draw_line(b.px(-20.0), b.py(1.0), b.px(-16.0), b.py(1.0))
                    .draw_line(b.px(-18.0), b.py(2.0), b.px(-14.0), b.py(2.0))
                    .draw_line(b.px(-16.0), b.py(3.0), b.px(-12.0), b.py(3.0))
                    .draw_line(b.px(-14.0), b.py(4.0), b.px(-10.0), b.py(4.0))
                    .draw_line(b.px(8.0), b.py(3.0), b.px(3.0), b.py(7.0))
                    .draw_line(b.px(7.0), b.py(3.0), b.px(2.0), b.py(7.0))
                    .fg_color(BLACK)
                    .draw_line(b.px(11.0), b.py(-3.0), b.px(12.0), b.py(-3.0));
            }
            FishKind::Puffer {
                puffed,
                main,
                bright,
                dark,
            } => {
                if !*puffed && rng.next_f32() < 0.002 {
                    *puffed = true;
                    b.vy = -6.0;
                    b.vx *= 0.5;
                }
                bb.fg_color(*main)
                    .fill(b.px(-4.0), b.py(-3.0), b.px(4.0), b.py(2.0))
                    .draw_line(b.px(5.0), b.py(-2.0), b.px(5.0), b.py(0.0))
                    .draw_line(b.px(-5.0), b.py(-2.0), b.px(-5.0), b.py(1.0))
                    .fill(b.px(-8.0), b.py(-4.0), b.px(-6.0), b.py(-2.0))
                    .fill(b.px(-8.0), b.py(0.0), b.px(-6.0), b.py(2.0))
                    .fg_color(*bright)
                    .draw_line(b.px(-4.0), b.py(-3.0), b.px(4.0), b.py(-3.0))
                    .fg_color(*dark)
                    .draw_line(b.px(-4.0), b.py(2.0), b.px(4.0), b.py(2.0))
                    .draw_line(b.px(4.0), b.py(1.0), b.px(4.0), b.py(2.0))
                    .fg_color(WHITE)
                    .fill(b.px(1.0), b.py(-2.0), b.px(3.0), b.py(0.0))
                    .fg_color(BLACK)
                    .set_pixel(b.px(2.0), b.py(-1.0));
                if *puffed {
                    bb.fg_color(*dark)
                        .fill(b.px(-2.0), b.py(3.0), b.px(4.0), b.py(6.0))
                        .draw_line(b.px(5.0), b.py(1.0), b.px(5.0), b.py(4.0))
                        .draw_line(b.px(-4.0), b.py(3.0), b.px(-4.0), b.py(4.0))
                        .draw_line(b.px(-3.0), b.py(3.0), b.px(-3.0), b.py(5.0))
                        .fg_color(*bright)
                        .draw_line(b.px(-2.0), b.py(-4.0), b.px(2.0), b.py(-4.0))
                        .set_pixel(b.px(-2.0), b.py(-5.0))
                        .set_pixel(b.px(1.0), b.py(-5.0))
                        .set_pixel(b.px(4.0), b.py(-4.0))
                        .set_pixel(b.px(-4.0), b.py(5.0))
                        .set_pixel(b.px(-1.0), b.py(6.0))
                        .set_pixel(b.px(2.0), b.py(6.0))
                        .set_pixel(b.px(5.0), b.py(3.0))
                        .set_pixel(b.px(6.0), b.py(-1.0))
                        .fg_color(WHITE)
                        .set_pixel(b.px(0.0), b.py(-1.0))
                        .set_pixel(b.px(4.0), b.py(-1.0))
                        .set_pixel(b.px(2.0), b.py(-3.0))
                        .set_pixel(b.px(2.0), b.py(1.0));
                }
            }
            FishKind::Sun {
                main,
                bright,
                dark,
                fin,
            } => {
                bb.fg_color(*main)
                    .fill(b.px(-7.0), b.py(-5.0), b.px(6.0), b.py(5.0))
                    .fg_color(*dark)
                    .draw_line(b.px(8.0), b.py(-1.0), b.px(8.0), b.py(1.0))
                    .draw_line(b.px(8.0), b.py(1.0), b.px(6.0), b.py(1.0))
                    .draw_line(b.px(6.0), b.py(1.0), b.px(6.0), b.py(5.0))
                    .draw_line(b.px(6.0), b.py(5.0), b.px(-7.0), b.py(5.0))
                    .draw_line(b.px(-7.0), b.py(5.0), b.px(-7.0), b.py(7.0))
                    .draw_line(b.px(-7.0), b.py(-7.0), b.px(-7.0), b.py(-5.0))
                    .draw_line(b.px(-7.0), b.py(7.0), b.px(-9.0), b.py(7.0))
                    .draw_line(b.px(-2.0), b.py(5.0), b.px(-2.0), b.py(8.0))
                    .draw_line(b.px(-2.0), b.py(8.0), b.px(0.0), b.py(8.0))
                    .draw_line(b.px(0.0), b.py(8.0), b.px(0.0), b.py(5.0))
                    .fg_color(*bright)
                    .draw_line(b.px(-9.0), b.py(7.0), b.px(-9.0), b.py(-7.0))
                    .draw_line(b.px(-9.0), b.py(-7.0), b.px(-7.0), b.py(-7.0))
                    .draw_line(b.px(-7.0), b.py(-5.0), b.px(6.0), b.py(-5.0))
                    .draw_line(b.px(6.0), b.py(-5.0), b.px(6.0), b.py(-1.0))
                    .draw_line(b.px(6.0), b.py(-1.0), b.px(8.0), b.py(-1.0))
                    .draw_line(b.px(-2.0), b.py(-5.0), b.px(-2.0), b.py(-8.0))
                    .draw_line(b.px(-2.0), b.py(-8.0), b.px(0.0), b.py(-8.0))
                    .draw_line(b.px(0.0), b.py(-8.0), b.px(0.0), b.py(-5.0))
                    .fg_color(*fin)
                    .set_pixel(b.px(4.0), b.py(-3.0))
                    .fill(b.px(-1.0), b.py(6.0), b.px(-1.0), b.py(7.0))
                    .fill(b.px(-1.0), b.py(-7.0), b.px(-1.0), b.py(-6.0))
                    .fill(b.px(-8.0), b.py(-6.0), b.px(-8.0), b.py(6.0))
                    .set_pixel(b.px(7.0), b.py(0.0));
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Effector {
    x: f32,
    y: f32,
    l: f32,
}

struct Kelp {
    chain: [Effector; 5],
    color: Rgba,
    lerp_factor: f32,
}

impl Kelp {
    fn new(anchor_x: f32, anchor_y: f32, layer: usize, length: f32, rng: &mut Rng) -> Self {
        let seg_len = length / 4.0;
        let mut chain = [Effector {
            x: anchor_x,
            y: anchor_y,
            l: seg_len,
        }; 5];
        for i in 1..5 {
            chain[i] = Effector {
                x: chain[i - 1].x,
                y: chain[i - 1].y - seg_len,
                l: seg_len,
            };
        }
        let mut color = KELP;
        color.g += (rng.next_f32() - 0.5) * KELP.g * 0.1;
        Self {
            chain,
            color,
            lerp_factor: 1.0 - layer as f32 / FLOOR_LAYERS as f32,
        }
    }

    fn draw(&self, bb: &mut Backbuffer, water: Rgba) {
        let color = self.color.lerp(water, self.lerp_factor);
        bb.fg_color(color);
        for i in 1..self.chain.len() {
            bb.draw_line(
                self.chain[i - 1].x,
                self.chain[i - 1].y,
                self.chain[i].x,
                self.chain[i].y,
            );
        }
    }
}

fn fabrik_solve(chain: &mut [Effector], mut goal: Vec2, iterations: usize) {
    let anchor_goal = Vec2::new(chain[0].x, chain[0].y);
    for _ in 0..iterations {
        for i in (1..chain.len()).rev() {
            chain[i].x = goal.x;
            chain[i].y = goal.y;
            let mut seg = Vec2::new(chain[i].x - chain[i - 1].x, chain[i].y - chain[i - 1].y);
            seg.normalize();
            chain[i - 1].x = goal.x - chain[i - 1].l * seg.x;
            chain[i - 1].y = goal.y - chain[i - 1].l * seg.y;
            goal = Vec2::new(chain[i - 1].x, chain[i - 1].y);
        }
        goal = anchor_goal;
        for i in 0..chain.len() - 1 {
            chain[i].x = goal.x;
            chain[i].y = goal.y;
            let mut seg = Vec2::new(chain[i].x - chain[i + 1].x, chain[i].y - chain[i + 1].y);
            seg.normalize();
            chain[i + 1].x = goal.x - chain[i + 1].l * seg.x;
            chain[i + 1].y = goal.y - chain[i + 1].l * seg.y;
            goal = Vec2::new(chain[i + 1].x, chain[i + 1].y);
        }
    }
}

struct Bubble {
    x: f32,
    y: f32,
    r: f32,
    lerp_factor: f32,
}

struct Attractor {
    x: f32,
    y: f32,
    dx: f32,
    strength: f32,
    max_distance: f32,
}

pub struct Aquarium {
    width: usize,
    height: usize,
    grid: FlowGrid,
    attractors: [Attractor; 1],
    sand_texture: Vec<f32>,
    kelp: Vec<Vec<Kelp>>,
    movable: Vec<Vec<Fish>>,
    bubbles: Vec<Vec<Bubble>>,
    rng: Rng,
}

impl Aquarium {
    pub fn new(width: usize, height: usize, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let mut sand_texture = Vec::with_capacity(SAND_TEXTURE_DENSITY * FLOOR_LAYERS);
        for _ in 0..(SAND_TEXTURE_DENSITY * FLOOR_LAYERS) {
            sand_texture.push(rng.next_f32() * (width - 1) as f32);
        }
        let mut kelp = Vec::with_capacity(FLOOR_LAYERS);
        let mut movable = Vec::with_capacity(FLOOR_LAYERS);
        let mut bubbles = Vec::with_capacity(FLOOR_LAYERS);
        for i in 0..FLOOR_LAYERS {
            let mut kl = Vec::with_capacity(KELP_DENSITY);
            for _ in 0..KELP_DENSITY {
                let ay = (height - 1 - FLOOR_LAYERS + i) as f32;
                kl.push(Kelp::new(
                    rng.next_f32() * (width - 1) as f32,
                    ay,
                    i,
                    rng.next_f32() * ay,
                    &mut rng,
                ));
            }
            kelp.push(kl);
            movable.push(Vec::new());

            let max_h = (height - 1 - FLOOR_LAYERS + i) as f32;
            let mut bl = Vec::with_capacity(BUBBLE_DENSITY);
            for _ in 0..BUBBLE_DENSITY {
                bl.push(Bubble {
                    x: rng.next_f32() * (width - 1) as f32,
                    y: rng.next_f32() * max_h,
                    r: rng.next_f32() * 2.0,
                    lerp_factor: 1.0 - i as f32 / FLOOR_LAYERS as f32,
                });
            }
            bubbles.push(bl);
        }
        let mut aq = Self {
            width,
            height,
            grid: FlowGrid::new(width, height, FLOW_GRID_RESOLUTION, FLOW_GRID_RESOLUTION),
            attractors: [Attractor {
                x: 0.0,
                y: -1.0,
                dx: WAVE_SPEED,
                strength: WAVE_STRENGTH,
                max_distance: MAX_WAVE_DEPTH,
            }],
            sand_texture,
            kelp,
            movable,
            bubbles,
            rng,
        };
        for _ in 0..FISH_COUNT {
            aq.spawn_fish();
        }
        aq
    }

    fn spawn_fish(&mut self) {
        let layer = (self.rng.next_f32() * (FLOOR_LAYERS - 1) as f32).round() as usize;
        let lf = (layer as f32 / FLOOR_LAYERS as f32 + 0.5).min(1.0);
        let spawn = self.rng.next_f32();
        let rand_color = |rng: &mut Rng, scale: f32| {
            Rgba::new(
                (rng.next_f32() * scale).round(),
                (rng.next_f32() * scale).round(),
                (rng.next_f32() * scale).round(),
                255.0,
            )
        };
        let (mut base, kind) = if spawn < 0.2 {
            let main = WATER_BASE.lerp(rand_color(&mut self.rng, 255.0), lf);
            (
                MovableBase::new(-6.0, -8.0, 5.0, 5.0),
                FishKind::Puffer {
                    puffed: false,
                    main,
                    bright: main.mul_clamped(1.3, 255.0),
                    dark: main.mul_clamped(0.6, 255.0),
                },
            )
        } else if spawn < 0.4 {
            let main = WATER_BASE.lerp(rand_color(&mut self.rng, 255.0), lf);
            (
                MovableBase::new(-6.0, -22.0, 7.0, 15.0),
                FishKind::Arawana {
                    main,
                    bright: main.mul_clamped(1.2, 255.0),
                    dark: main.mul_clamped(0.8, 255.0),
                    fin: main.mul_clamped(0.6, 255.0),
                },
            )
        } else {
            let main = WATER_BASE.lerp(rand_color(&mut self.rng, 255.0), lf);
            let fin = WATER_BASE.lerp(rand_color(&mut self.rng, 64.0), lf);
            (
                MovableBase::new(-7.0, -9.0, 7.0, 8.0),
                FishKind::Sun {
                    main,
                    bright: main.mul_clamped(1.3, 255.0),
                    dark: main.mul_clamped(0.6, 255.0),
                    fin,
                },
            )
        };
        let orientation = if self.rng.next_f32() < 0.5 { -1.0 } else { 1.0 };
        let y = self.rng.next_f32()
            * (self.height as f32 - base.height - FLOOR_LAYERS as f32 + layer as f32)
            - base.y_offset;
        let x_off = base.width + base.x_offset;
        base.vx = FISH_VELOCITY * (self.rng.next_f32() + 0.5);
        base.vy = 0.0;
        base.xo = orientation;
        base.yo = 1.0;
        base.x = if orientation > 0.0 {
            -x_off
        } else {
            self.width as f32 + x_off
        };
        base.y = y;
        self.movable[layer].push(Fish { base, kind });
    }
}

impl Visualization for Aquarium {
    fn name(&self) -> &'static str {
        "Aquarium"
    }

    fn audio(&self) -> Option<&'static str> {
        Some("aquarium.mp3")
    }

    fn volume(&self) -> u8 {
        18
    }

    fn run(&mut self, bb: &mut Backbuffer, ctx: &FrameContext) -> Option<&'static str> {
        let dt = ctx.dt_ms as f32;
        let speed = dt / BASE_FRAME_TIME;
        for a in &mut self.attractors {
            a.x += a.dx * speed;
            if a.x > (self.grid.res_x + 2) as f32 || a.x < -3.0 {
                a.dx *= -1.0;
            }
        }
        let attractors = &self.attractors;
        self.grid.map(|x, y, v| {
            v.y = -1.0;
            v.x = 0.0;
            for a in attractors {
                if (x - a.x).signum() != a.dx.signum() {
                    let mut dir = Vec2::new(a.x - x, a.y - y);
                    let dist = dir.length();
                    if dist != 0.0 {
                        dir.x /= dist;
                        let scaled = dist.min(a.max_distance) / a.max_distance;
                        v.x += dir.x * (1.0 - scaled) * a.strength;
                    }
                }
            }
            v.normalize();
        });

        let w = self.width as f32;
        let h = self.height as f32;

        for layer in 0..FLOOR_LAYERS {
            for k in &mut self.kelp[layer] {
                let eff = k.chain[k.chain.len() - 1];
                let vec = self
                    .grid
                    .get_vector(eff.x.clamp(0.0, w - 1.0), eff.y.clamp(0.0, h - 1.0));
                let end = Vec2::new(eff.x + vec.x, eff.y + vec.y);
                fabrik_solve(&mut k.chain, end, ITERATIONS);
            }
            let max_h = (self.height - 1 - FLOOR_LAYERS + layer) as f32;
            for b in &mut self.bubbles[layer] {
                let vec = self
                    .grid
                    .get_vector(b.x.clamp(0.0, w - 1.0), b.y.clamp(0.0, h - 1.0));
                b.x += vec.x * speed;
                if b.x > w - 1.0 || b.x < 0.0 {
                    b.x = self.rng.next_f32() * (w - 1.0);
                }
                b.y += vec.y * BUBBLE_RISING_SPEED * speed;
                if b.y > max_h || b.y < 0.0 {
                    b.y = max_h;
                    b.x = self.rng.next_f32() * (w - 1.0);
                }
            }
        }

        let mut respawn = 0;
        for layer in 0..FLOOR_LAYERS {
            let mut i = self.movable[layer].len();
            while i > 0 {
                i -= 1;
                let m = &mut self.movable[layer][i];
                m.base.move_position(dt);
                let (top, left, bottom, right) = m.base.bounding_rect();
                if right < 0.0 || left > w || bottom < 0.0 || top > h {
                    self.movable[layer].swap_remove(i);
                    respawn += 1;
                }
            }
        }
        for _ in 0..respawn {
            self.spawn_fish();
        }

        bb.clear();

        for y in 0..self.height {
            let yf = y as f32;
            let water = Rgba::new(
                (WATER.r - yf).max(0.0),
                (WATER.g - yf).max(0.0),
                (WATER.b - yf * 2.0).max(0.0),
                255.0,
            );
            if y > self.height - FLOOR_LAYERS {
                let layer = y - (self.height - FLOOR_LAYERS);
                let lf = layer as f32 / FLOOR_LAYERS as f32;
                let light = water.lerp(SAND_BASE, lf);
                let dark = water.lerp(SAND_DARK, lf);
                bb.fg_color(light).draw_line(0.0, yf, w - 1.0, yf);
                for i in 0..SAND_TEXTURE_DENSITY {
                    bb.fg_color(dark)
                        .set_pixel(self.sand_texture[layer * SAND_TEXTURE_DENSITY + i], yf);
                }
            } else {
                bb.fg_color(water).draw_line(0.0, yf, w - 1.0, yf);
            }
        }

        for layer in 0..FLOOR_LAYERS {
            for k in &self.kelp[layer] {
                k.draw(bb, WATER_BASE);
            }
            for m in &mut self.movable[layer] {
                m.draw(bb, &mut self.rng);
            }
            bb.blend_mode(BlendMode::Alpha(1.0));
            for b in &self.bubbles[layer] {
                bb.fg_color(Rgba::new(0.0, 32.0, 128.0, 128.0 * b.lerp_factor))
                    .draw_circle(b.x, b.y, b.r);
            }
            bb.blend_mode(BlendMode::None);
        }

        None
    }
}
