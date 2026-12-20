use crate::audio::AudioPlayer;
use crate::qr::{render_connect_screen, render_connecting_screen, render_qr_screen, QrBadge};
use crate::wifi::{detect_local_ipv4, format_http_url};
use pixelheart_core::backbuffer::Backbuffer;
use pixelheart_core::viz::{create_visualizations, FrameContext, Visualization};
use pixelheart_core::{MATRIX_HEIGHT, MATRIX_WIDTH};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MatrixDisplayMode {
    Normal,
    SetupQr(String),
    Connecting,
    ConnectedQr(String),
}

pub enum MatrixCmd {
    SetState { visualization: usize, on: bool },
    SetDisplayMode(MatrixDisplayMode),
    SetConnectUrl(String),
    Identify,
    Shutdown,
}

#[derive(Clone)]
pub struct MatrixHandle {
    tx: Sender<MatrixCmd>,
}

impl MatrixHandle {
    pub fn set_state(&self, visualization: usize, on: bool) {
        let _ = self.tx.send(MatrixCmd::SetState { visualization, on });
    }

    pub fn set_display_mode(&self, mode: MatrixDisplayMode) {
        let _ = self.tx.send(MatrixCmd::SetDisplayMode(mode));
    }

    pub fn set_connect_url(&self, url: String) {
        let _ = self.tx.send(MatrixCmd::SetConnectUrl(url));
    }

    pub fn identify(&self) {
        let _ = self.tx.send(MatrixCmd::Identify);
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(MatrixCmd::Shutdown);
    }
}

fn local_utc_offset_secs() -> i32 {
    unsafe {
        let mut now: libc::time_t = 0;
        libc::time(&mut now);
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            0
        } else {
            tm.tm_gmtoff as i32
        }
    }
}

fn unix_time_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

trait LedOutput {
    fn width(&self) -> usize;
    fn height(&self) -> usize;
    fn present(&mut self, rgb: &[u8]);
    fn fill(&mut self, r: u8, g: u8, b: u8);
    fn clear(&mut self);
}

struct NullLedOutput {
    width: usize,
    height: usize,
}

impl LedOutput for NullLedOutput {
    fn width(&self) -> usize {
        self.width
    }
    fn height(&self) -> usize {
        self.height
    }
    fn present(&mut self, _rgb: &[u8]) {}
    fn fill(&mut self, _r: u8, _g: u8, _b: u8) {}
    fn clear(&mut self) {}
}

#[cfg(all(target_os = "linux", any(target_arch = "arm", target_arch = "aarch64")))]
mod pi_matrix {
    use super::LedOutput;
    use rpi_led_matrix::{LedCanvas, LedColor, LedMatrix, LedMatrixOptions, LedRuntimeOptions};

    pub struct PiLedOutput {
        matrix: LedMatrix,
        canvas: Option<LedCanvas>,
        width: usize,
        height: usize,
    }

    impl PiLedOutput {
        pub fn new(width: usize, height: usize, production: bool) -> Result<Self, String> {
            let mut opts = LedMatrixOptions::new();
            opts.set_rows(height as u32);
            opts.set_cols(width as u32);
            opts.set_hardware_mapping("adafruit-hat-pwm");
            opts.set_hardware_pulsing(production);
            opts.set_pwm_lsb_nanoseconds(130);
            opts.set_pwm_dither_bits(0);
            opts.set_refresh_rate(false);

            // Work around an upstream bug in rpi-led-matrix 0.4.0 where
            // `LedRuntimeOptions::set_drop_privileges(false)` writes `0` instead of `-1`.
            // In `led-matrix-c.cc`, `if (rt_opts->drop_privileges)` skips `0` and leaves
            // the C++ default (`1`), causing the library to drop root to `daemon` before
            // PixelHeart can drop privileges to `pi`.
            // `daemon` MUST be `0` (not `-1`!): in `led-matrix.cc:641`, `daemon < 0`
            // sets `allow_daemon = false` which prevents `SetGPIO()` from starting the
            // refresh thread (`updater_ == NULL`), causing `SwapOnVSync()` to SIGSEGV.
            // `drop_privileges` MUST be `-1` so `led-matrix-c.cc`'s `if (rt_opts->drop_privileges)`
            // copies `-1` and skips dropping root to `daemon`.
            let raw_rt = rpi_led_matrix_sys::CLedRuntimeOptions {
                gpio_slowdown: 3,
                daemon: 0,
                drop_privileges: -1,
                do_gpio_init: true,
            };
            // SAFETY: `LedRuntimeOptions` is a single-field newtype wrapping `CLedRuntimeOptions`
            // in rpi-led-matrix 0.4.0 (size checked at compile time by `transmute`).
            let rt_opts: LedRuntimeOptions = unsafe { std::mem::transmute(raw_rt) };

            let matrix = LedMatrix::new(Some(opts), Some(rt_opts)).map_err(|e| e.to_string())?;
            let canvas = matrix.offscreen_canvas();
            let (cw, ch) = canvas.canvas_size();
            Ok(Self {
                matrix,
                canvas: Some(canvas),
                width: cw as usize,
                height: ch as usize,
            })
        }
    }

    impl LedOutput for PiLedOutput {
        fn width(&self) -> usize {
            self.width
        }

        fn height(&self) -> usize {
            self.height
        }

        fn present(&mut self, rgb: &[u8]) {
            let mut canvas = self.canvas.take().expect("canvas missing");
            let w = self.width;
            let h = self.height;
            for y in 0..h {
                let row_off = y * w * 3;
                for x in 0..w {
                    let idx = row_off + x * 3;
                    canvas.set(
                        x as i32,
                        y as i32,
                        &LedColor {
                            red: rgb[idx],
                            green: rgb[idx + 1],
                            blue: rgb[idx + 2],
                        },
                    );
                }
            }
            self.canvas = Some(self.matrix.swap(canvas));
        }

        fn fill(&mut self, r: u8, g: u8, b: u8) {
            let mut canvas = self.canvas.take().expect("canvas missing");
            canvas.fill(&LedColor {
                red: r,
                green: g,
                blue: b,
            });
            self.canvas = Some(self.matrix.swap(canvas));
        }

        fn clear(&mut self) {
            let mut canvas = self.canvas.take().expect("canvas missing");
            canvas.clear();
            self.canvas = Some(self.matrix.swap(canvas));
        }
    }
}

fn create_output(headless: bool, production: bool) -> Result<Box<dyn LedOutput>, String> {
    if headless {
        return Ok(Box::new(NullLedOutput {
            width: MATRIX_WIDTH,
            height: MATRIX_HEIGHT,
        }));
    }

    #[cfg(all(target_os = "linux", any(target_arch = "arm", target_arch = "aarch64")))]
    {
        Ok(Box::new(pi_matrix::PiLedOutput::new(
            MATRIX_WIDTH,
            MATRIX_HEIGHT,
            production,
        )?))
    }

    #[cfg(not(all(target_os = "linux", any(target_arch = "arm", target_arch = "aarch64"))))]
    {
        let _ = production;
        eprintln!("Non-Pi platform detected; running with null LED output");
        Ok(Box::new(NullLedOutput {
            width: MATRIX_WIDTH,
            height: MATRIX_HEIGHT,
        }))
    }
}

struct RenderWorker {
    output: Box<dyn LedOutput>,
    backbuffer: Backbuffer,
    visualizations: Vec<Box<dyn Visualization>>,
    audio: AudioPlayer,
    identifying: Arc<AtomicBool>,
    visualization: usize,
    on: bool,
    display_mode: MatrixDisplayMode,
    http_port: u16,
    explicit_connect_url: Option<String>,
    resolved_connect_url: String,
    overlay_tick: u64,
    last_queued_audio: Option<&'static str>,
    latitude: f64,
    longitude: f64,
    frame_duration: Duration,
}

impl RenderWorker {
    fn connect_viz_index(&self) -> usize {
        self.visualizations.len()
    }

    fn is_connect_viz(&self) -> bool {
        self.visualization == self.connect_viz_index()
    }

    fn refresh_connect_url(&mut self) {
        if let Some(ref url) = self.explicit_connect_url {
            self.resolved_connect_url = url.clone();
            return;
        }
        let host = detect_local_ipv4().unwrap_or_else(|| "pixelheart.local".into());
        self.resolved_connect_url = format_http_url(&host, self.http_port);
    }

    fn set_connect_url(&mut self, url: String) {
        self.resolved_connect_url = url.clone();
        self.explicit_connect_url = Some(url);
    }

    fn is_active(&self) -> bool {
        self.display_mode != MatrixDisplayMode::Normal || self.on
    }

    fn sync_audio_for_normal(&mut self, force_restart: bool) {
        if self.display_mode != MatrixDisplayMode::Normal || !self.on || self.is_connect_viz() {
            self.last_queued_audio = None;
            self.audio.stop();
            return;
        }
        if force_restart {
            self.last_queued_audio = None;
            let viz = &self.visualizations[self.visualization];
            self.audio.volume(viz.volume());
            if let Some(file) = viz.audio() {
                self.audio.play(file);
            } else {
                self.audio.stop();
            }
        }
    }

    fn apply_state(&mut self, visualization: usize, on: bool) {
        let prev_on = self.on;
        let prev_viz = self.visualization;
        // Allow indices 0..visualizations.len() for scenes plus `visualizations.len()` for "Connect".
        let clamped = visualization.min(self.connect_viz_index());
        self.visualization = clamped;
        self.on = on;

        if self.is_connect_viz() && (!prev_on || prev_viz != self.visualization) {
            self.refresh_connect_url();
            self.overlay_tick = 0;
        }

        if self.display_mode == MatrixDisplayMode::Normal {
            if !self.on {
                self.sync_audio_for_normal(false);
                self.output.clear();
            } else if !prev_on || prev_viz != self.visualization {
                self.sync_audio_for_normal(true);
            }
        }
    }

    fn apply_display_mode(&mut self, mode: MatrixDisplayMode) {
        let prev = self.display_mode.clone();
        self.display_mode = mode;
        self.overlay_tick = 0;

        if self.display_mode != MatrixDisplayMode::Normal {
            self.last_queued_audio = None;
            self.audio.stop();
        } else if prev != MatrixDisplayMode::Normal {
            if self.on {
                self.sync_audio_for_normal(true);
            } else {
                self.output.clear();
            }
        }
    }

    fn run_identify(&mut self) {
        let was_on = self.on;
        if was_on && self.display_mode == MatrixDisplayMode::Normal {
            self.apply_state(self.visualization, false);
        }

        let mut on_flash = true;
        for _ in 0..=10 {
            if on_flash {
                self.output.fill(255, 255, 255);
            } else {
                self.output.clear();
            }
            on_flash = !on_flash;
            thread::sleep(Duration::from_millis(100));
        }

        self.output.clear();
        if was_on && self.display_mode == MatrixDisplayMode::Normal {
            self.apply_state(self.visualization, true);
        }
        self.identifying.store(false, Ordering::SeqCst);
    }

    fn render_frame(&mut self, dt_ms: f64) {
        match &self.display_mode {
            MatrixDisplayMode::SetupQr(url) => {
                if let Err(err) = render_qr_screen(
                    &mut self.backbuffer,
                    url,
                    QrBadge::SetupWifi,
                    self.overlay_tick,
                ) {
                    eprintln!("Setup QR render error: {}", err);
                }
                self.overlay_tick = self.overlay_tick.wrapping_add(1);
                self.output.present(self.backbuffer.rgb_buffer());
            }
            MatrixDisplayMode::Connecting => {
                render_connecting_screen(&mut self.backbuffer, self.overlay_tick);
                self.overlay_tick = self.overlay_tick.wrapping_add(1);
                self.output.present(self.backbuffer.rgb_buffer());
            }
            MatrixDisplayMode::ConnectedQr(url) => {
                if let Err(err) = render_qr_screen(
                    &mut self.backbuffer,
                    url,
                    QrBadge::ConnectedHeart,
                    self.overlay_tick,
                ) {
                    eprintln!("Connected QR render error: {}", err);
                }
                self.overlay_tick = self.overlay_tick.wrapping_add(1);
                self.output.present(self.backbuffer.rgb_buffer());
            }
            MatrixDisplayMode::Normal => {
                if self.is_connect_viz() {
                    render_connect_screen(
                        &mut self.backbuffer,
                        &self.resolved_connect_url,
                        self.overlay_tick,
                    );
                    self.overlay_tick = self.overlay_tick.wrapping_add(1);
                    self.output.present(self.backbuffer.rgb_buffer());
                    return;
                }
                let ctx = FrameContext {
                    dt_ms,
                    unix_ms: unix_time_ms(),
                    tz_offset_secs: local_utc_offset_secs(),
                    latitude: self.latitude,
                    longitude: self.longitude,
                };
                let viz = &mut self.visualizations[self.visualization];
                let queued = viz.run(&mut self.backbuffer, &ctx);
                if let Some(file) = queued {
                    if self.last_queued_audio != Some(file) {
                        self.last_queued_audio = Some(file);
                        self.audio.queue(file);
                    }
                }
                self.output.present(self.backbuffer.rgb_buffer());
            }
        }
    }
}

/// Spawns the dedicated LED matrix render thread.
/// Blocks until hardware initialization finishes so callers can safely drop root privileges afterward.
pub fn spawn_matrix_thread(
    headless: bool,
    production: bool,
    latitude: f64,
    longitude: f64,
    fps: u32,
    http_port: u16,
    audio: AudioPlayer,
    identifying: Arc<AtomicBool>,
) -> Result<(MatrixHandle, thread::JoinHandle<()>), String> {
    let (cmd_tx, cmd_rx) = mpsc::channel::<MatrixCmd>();
    let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), String>>(1);

    let join = thread::Builder::new()
        .name("pixelheart-matrix".into())
        .spawn(move || {
            let output = match create_output(headless, production) {
                Ok(mut out) => {
                    out.clear();
                    let _ = init_tx.send(Ok(()));
                    out
                }
                Err(err) => {
                    let _ = init_tx.send(Err(err));
                    return;
                }
            };

            let w = output.width();
            let h = output.height();
            let seed = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0x1234_5678);

            let initial_host =
                detect_local_ipv4().unwrap_or_else(|| "pixelheart.local".into());
            let mut worker = RenderWorker {
                output,
                backbuffer: Backbuffer::new(w, h),
                visualizations: create_visualizations(w, h, seed),
                audio,
                identifying,
                visualization: 0,
                on: false,
                display_mode: MatrixDisplayMode::Normal,
                http_port,
                explicit_connect_url: None,
                resolved_connect_url: format_http_url(&initial_host, http_port),
                overlay_tick: 0,
                last_queued_audio: None,
                latitude,
                longitude,
                frame_duration: Duration::from_secs_f64(1.0 / (fps.max(1) as f64)),
            };

            let mut last_frame = Instant::now();
            let mut next_frame = Instant::now();

            loop {
                if !worker.is_active() {
                    match cmd_rx.recv() {
                        Ok(MatrixCmd::SetState { visualization, on }) => {
                            worker.apply_state(visualization, on);
                            last_frame = Instant::now();
                            next_frame = last_frame;
                        }
                        Ok(MatrixCmd::SetDisplayMode(mode)) => {
                            worker.apply_display_mode(mode);
                            last_frame = Instant::now();
                            next_frame = last_frame;
                        }
                        Ok(MatrixCmd::SetConnectUrl(url)) => {
                            worker.set_connect_url(url);
                        }
                        Ok(MatrixCmd::Identify) => {
                            worker.run_identify();
                            last_frame = Instant::now();
                            next_frame = last_frame;
                        }
                        Ok(MatrixCmd::Shutdown) | Err(_) => break,
                    }
                    continue;
                }

                let mut should_exit = false;
                loop {
                    match cmd_rx.try_recv() {
                        Ok(MatrixCmd::SetState { visualization, on }) => {
                            worker.apply_state(visualization, on);
                        }
                        Ok(MatrixCmd::SetDisplayMode(mode)) => {
                            worker.apply_display_mode(mode);
                        }
                        Ok(MatrixCmd::SetConnectUrl(url)) => {
                            worker.set_connect_url(url);
                        }
                        Ok(MatrixCmd::Identify) => {
                            worker.run_identify();
                            last_frame = Instant::now();
                            next_frame = last_frame;
                        }
                        Ok(MatrixCmd::Shutdown) | Err(mpsc::TryRecvError::Disconnected) => {
                            should_exit = true;
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                    }
                }
                if should_exit {
                    break;
                }
                if !worker.is_active() {
                    continue;
                }

                let now = Instant::now();
                let dt_ms = now.duration_since(last_frame).as_secs_f64() * 1000.0;
                last_frame = now;
                worker.render_frame(dt_ms.min(1000.0));

                next_frame += worker.frame_duration;
                let after = Instant::now();
                if next_frame > after {
                    let wait = next_frame - after;
                    match cmd_rx.recv_timeout(wait) {
                        Ok(MatrixCmd::SetState { visualization, on }) => {
                            worker.apply_state(visualization, on);
                        }
                        Ok(MatrixCmd::SetDisplayMode(mode)) => {
                            worker.apply_display_mode(mode);
                        }
                        Ok(MatrixCmd::SetConnectUrl(url)) => {
                            worker.set_connect_url(url);
                        }
                        Ok(MatrixCmd::Identify) => {
                            worker.run_identify();
                            last_frame = Instant::now();
                            next_frame = last_frame;
                        }
                        Ok(MatrixCmd::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                } else {
                    next_frame = after;
                }
            }

            worker.audio.stop();
            worker.output.clear();
        })
        .map_err(|e| format!("failed to spawn matrix thread: {}", e))?;

    match init_rx.recv() {
        Ok(Ok(())) => Ok((MatrixHandle { tx: cmd_tx }, join)),
        Ok(Err(err)) => {
            let _ = join.join();
            Err(err)
        }
        Err(_) => {
            let _ = join.join();
            Err("matrix thread exited unexpectedly during initialization".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct CaptureOutput {
        width: usize,
        height: usize,
        last_frame: Vec<u8>,
    }

    impl LedOutput for CaptureOutput {
        fn width(&self) -> usize {
            self.width
        }
        fn height(&self) -> usize {
            self.height
        }
        fn present(&mut self, rgb: &[u8]) {
            self.last_frame = rgb.to_vec();
        }
        fn fill(&mut self, _r: u8, _g: u8, _b: u8) {}
        fn clear(&mut self) {
            self.last_frame.clear();
        }
    }

    #[test]
    fn connect_visualization_renders_web_ui_qr_at_index_4() {
        let output = CaptureOutput {
            width: MATRIX_WIDTH,
            height: MATRIX_HEIGHT,
            last_frame: Vec::new(),
        };
        let audio = AudioPlayer::new(0.5, PathBuf::from("."), "true".into(), "true".into());
        let mut worker = RenderWorker {
            output: Box::new(output),
            backbuffer: Backbuffer::new(MATRIX_WIDTH, MATRIX_HEIGHT),
            visualizations: create_visualizations(MATRIX_WIDTH, MATRIX_HEIGHT, 42),
            audio,
            identifying: Arc::new(AtomicBool::new(false)),
            visualization: 0,
            on: false,
            display_mode: MatrixDisplayMode::Normal,
            http_port: 80,
            explicit_connect_url: Some("http://192.168.0.6".into()),
            resolved_connect_url: "http://192.168.0.6".into(),
            overlay_tick: 0,
            last_queued_audio: None,
            latitude: 37.563,
            longitude: -122.3255,
            frame_duration: Duration::from_millis(33),
        };

        assert_eq!(worker.connect_viz_index(), 4);
        worker.apply_state(4, true);
        assert!(worker.is_connect_viz());
        worker.render_frame(33.3);

        // Compare against directly rendering the expected QR screen for tick 0.
        let mut expected = Backbuffer::new(MATRIX_WIDTH, MATRIX_HEIGHT);
        render_connect_screen(&mut expected, "http://192.168.0.6", 0);
        assert_eq!(worker.backbuffer.rgb_buffer(), expected.rgb_buffer());

        // Out-of-range indices clamp to Connect (4) rather than panicking.
        worker.apply_state(99, true);
        assert_eq!(worker.visualization, 4);
    }
}
