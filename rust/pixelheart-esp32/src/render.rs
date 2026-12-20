//! 64x32 pixelheart-core f32 render loop + QR code screen renderer for ESP32-S3.

use crate::state::{DeviceMode, SharedState};
use log::info;
use pixelheart_core::backbuffer::Backbuffer;
use pixelheart_core::qr::{
    render_connect_screen, render_connecting_screen, render_qr_screen, QrBadge,
};
use pixelheart_core::viz::{create_visualizations, FrameContext};
use pixelheart_core::{MATRIX_HEIGHT, MATRIX_WIDTH};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const TARGET_FPS: u32 = 30;
const DEFAULT_LAT: f64 = 37.563;
const DEFAULT_LON: f64 = -122.3255;

/// Hardware output abstraction for a 64x32 RGB LED panel (e.g. HUB75 LCD_CAM/DMA).
pub trait PanelOutput: Send {
    fn present(&mut self, rgb: &[u8]);
    fn clear(&mut self);
}

/// Default no-op panel output until board-specific HUB75 GPIO pins are wired.
pub struct NullPanelOutput;

impl PanelOutput for NullPanelOutput {
    fn present(&mut self, _rgb: &[u8]) {}
    fn clear(&mut self) {}
}

pub fn spawn_render_thread(state: Arc<SharedState>, mut output: Box<dyn PanelOutput>) {
    let _ = std::thread::Builder::new()
        .name("ph-render".into())
        .stack_size(12 * 1024)
        .spawn(move || {
            info!(
                "PixelHeart ESP32-S3 render loop started ({}x{} @ {} FPS, f32)",
                MATRIX_WIDTH, MATRIX_HEIGHT, TARGET_FPS
            );
            let mut bb = Backbuffer::new(MATRIX_WIDTH, MATRIX_HEIGHT);
            let mut vizs = create_visualizations(MATRIX_WIDTH, MATRIX_HEIGHT, 0x5048_4553);
            let frame_duration = Duration::from_secs_f64(1.0 / TARGET_FPS as f64);
            let mut last = Instant::now();
            let mut tick: u64 = 0;

            loop {
                let now = Instant::now();
                let dt_ms = now.duration_since(last).as_secs_f64() * 1000.0;
                last = now;
                tick = tick.wrapping_add(1);

                let mode = state.mode.lock().unwrap().clone();
                match mode {
                    DeviceMode::SetupAp { ip, .. } => {
                        let url = format!("http://{}", ip);
                        let _ = render_qr_screen(&mut bb, &url, QrBadge::SetupWifi, tick);
                        output.present(bb.rgb_buffer());
                    }
                    DeviceMode::ConnectedQr { ip, .. } => {
                        let url = format!("http://{}", ip);
                        render_connect_screen(&mut bb, &url, tick);
                        output.present(bb.rgb_buffer());
                    }
                    DeviceMode::Connecting { .. } | DeviceMode::Booting => {
                        render_connecting_screen(&mut bb, tick);
                        output.present(bb.rgb_buffer());
                    }
                    DeviceMode::Running { ip, .. } => {
                        let viz_state = *state.viz.lock().unwrap();
                        if !viz_state.on {
                            output.clear();
                        } else if viz_state.visualization >= vizs.len() {
                            let url = ip
                                .as_deref()
                                .map(|addr| format!("http://{}", addr))
                                .unwrap_or_else(|| "http://pixelheart.local".into());
                            render_connect_screen(&mut bb, &url, tick);
                            output.present(bb.rgb_buffer());
                        } else {
                            let unix_ms = SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .map(|d| d.as_secs_f64() * 1000.0)
                                .unwrap_or(1_797_577_200_000.0);
                            let ctx = FrameContext {
                                dt_ms,
                                unix_ms,
                                tz_offset_secs: -8 * 3600,
                                latitude: DEFAULT_LAT,
                                longitude: DEFAULT_LON,
                            };
                            vizs[viz_state.visualization].run(&mut bb, &ctx);
                            output.present(bb.rgb_buffer());
                        }
                    }
                }

                let elapsed = now.elapsed();
                if elapsed < frame_duration {
                    std::thread::sleep(frame_duration - elapsed);
                }
            }
        });
}
