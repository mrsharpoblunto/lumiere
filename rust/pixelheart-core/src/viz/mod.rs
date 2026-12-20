pub mod aquarium;
pub mod bonsai;
pub mod fire;
pub mod snowy_cabin;

use crate::backbuffer::Backbuffer;

#[derive(Clone, Copy, Debug)]
pub struct FrameContext {
    /// Elapsed time since previous frame in milliseconds.
    pub dt_ms: f64,
    /// Current wall-clock Unix timestamp in milliseconds.
    pub unix_ms: f64,
    /// Local timezone offset east of UTC in seconds (e.g. -28800 for PST).
    pub tz_offset_secs: i32,
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Clone, Debug)]
pub enum DebugParamKind {
    Time,
    Number { min: f64, max: f64, increment: f64 },
}

#[derive(Clone, Debug)]
pub struct DebugParamInfo {
    pub name: &'static str,
    pub kind: DebugParamKind,
    pub value: f64,
}

pub trait Visualization {
    fn name(&self) -> &'static str;
    fn audio(&self) -> Option<&'static str>;
    fn volume(&self) -> u8;

    /// Advances the simulation and draws a frame into `backbuffer`.
    /// Returns an optional audio filename to queue for playback.
    fn run(&mut self, backbuffer: &mut Backbuffer, ctx: &FrameContext) -> Option<&'static str>;

    fn debug_params(&self) -> Vec<DebugParamInfo> {
        Vec::new()
    }

    fn set_debug_param(&mut self, _name: &str, _value: f64) {}
}

/// Creates the canonical ordered list of PixelHeart visualizations:
/// 0 = Aquarium, 1 = Bonsai, 2 = Fire, 3 = Snowy Cabin.
pub fn create_visualizations(
    width: usize,
    height: usize,
    seed: u64,
) -> Vec<Box<dyn Visualization>> {
    vec![
        Box::new(aquarium::Aquarium::new(width, height, seed.wrapping_add(1))),
        Box::new(bonsai::Bonsai::new(width, height, seed.wrapping_add(2))),
        Box::new(fire::Fire::new(width, height, seed.wrapping_add(3))),
        Box::new(snowy_cabin::SnowyCabin::new(
            width,
            height,
            seed.wrapping_add(4),
        )),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MATRIX_HEIGHT, MATRIX_WIDTH};

    #[test]
    fn all_visualizations_render_nonzero_frames() {
        let mut vizs = create_visualizations(MATRIX_WIDTH, MATRIX_HEIGHT, 12345);
        assert_eq!(vizs.len(), 4);
        assert_eq!(vizs[0].name(), "Aquarium");
        assert_eq!(vizs[1].name(), "Bonsai");
        assert_eq!(vizs[2].name(), "Fire");
        assert_eq!(vizs[3].name(), "Snowy Cabin");

        let mut bb = Backbuffer::new(MATRIX_WIDTH, MATRIX_HEIGHT);
        // Test across day, sunset, and night
        let timestamps = [
            1_797_537_600_000.0, // 12:00 PST
            1_797_553_500_000.0, // 16:25 PST (sunset)
            1_797_577_200_000.0, // 23:00 PST (night + aurora/moon)
        ];

        for viz in &mut vizs {
            for &t in &timestamps {
                let ctx = FrameContext {
                    dt_ms: 33.333,
                    unix_ms: t,
                    tz_offset_secs: -8 * 3600,
                    latitude: 37.563,
                    longitude: -122.3255,
                };
                for step in 0..5 {
                    let mut c = ctx;
                    c.unix_ms += step as f64 * 33.333;
                    viz.run(&mut bb, &c);
                }
                let non_zero = bb.rgb_buffer().iter().any(|&b| b > 0);
                assert!(non_zero, "{} produced all-black frame at t={}", viz.name(), t);
            }
        }
    }

    #[test]
    fn snowy_cabin_aurora_animates_at_large_unix_timestamps() {
        let mut cabin = snowy_cabin::SnowyCabin::new(MATRIX_WIDTH, MATRIX_HEIGHT, 99);
        let mut bb = Backbuffer::new(MATRIX_WIDTH, MATRIX_HEIGHT);
        let base_t = 1_797_577_200_000.0; // 23:00 PST (deep night, full aurora)
        let mut ctx = FrameContext {
            dt_ms: 0.0, // freeze particle dt so only wall-clock aurora changes
            unix_ms: base_t,
            tz_offset_secs: -8 * 3600,
            latitude: 37.563,
            longitude: -122.3255,
        };

        cabin.run(&mut bb, &ctx);
        let frame_a = bb.rgb_buffer().to_vec();

        // Advance 2 seconds of wall-clock time while holding dt_ms = 0
        ctx.unix_ms = base_t + 2_000.0;
        cabin.run(&mut bb, &ctx);
        let frame_b = bb.rgb_buffer().to_vec();

        let sky_bytes = MATRIX_WIDTH * 16 * 3;
        let changed = frame_a[..sky_bytes]
            .iter()
            .zip(&frame_b[..sky_bytes])
            .filter(|(a, b)| a != b)
            .count();
        assert!(
            changed > 50,
            "expected aurora sky pixels to animate across modern Unix timestamps, only {changed} channel bytes changed"
        );
    }
}
