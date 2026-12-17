use lumiere_core::backbuffer::Backbuffer;
use lumiere_core::viz::{create_visualizations, FrameContext, Visualization};
use lumiere_core::{MATRIX_HEIGHT, MATRIX_WIDTH};
use serde::Deserialize;
use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static SHUTDOWN: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_signal(_sig: libc::c_int) {
    SHUTDOWN.store(true, Ordering::SeqCst);
}

fn install_signal_handlers() {
    unsafe {
        libc::signal(libc::SIGINT, handle_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, handle_signal as *const () as libc::sighandler_t);
    }
}

/// Returns the current local UTC offset in seconds (east of UTC) using `localtime_r`.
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

#[derive(Debug, Clone, Copy, Deserialize, Default)]
struct MatrixState {
    visualization: usize,
    on: bool,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type")]
enum IncomingMessage {
    #[serde(rename = "set-state")]
    SetState { state: MatrixState },
    #[serde(rename = "identify")]
    Identify,
}

enum Command {
    Message(IncomingMessage),
    Eof,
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

impl NullLedOutput {
    fn new(width: usize, height: usize) -> Self {
        Self { width, height }
    }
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
        pub fn new(width: usize, height: usize, production: bool) -> Result<Self, &'static str> {
            let mut opts = LedMatrixOptions::new();
            opts.set_rows(height as u32);
            opts.set_cols(width as u32);
            opts.set_hardware_mapping("adafruit-hat-pwm");
            opts.set_hardware_pulsing(production);
            opts.set_pwm_lsb_nanoseconds(130);
            opts.set_pwm_dither_bits(0);
            opts.set_refresh_rate(false);

            let mut rt_opts = LedRuntimeOptions::new();
            rt_opts.set_drop_privileges(false);
            rt_opts.set_gpio_slowdown(3);

            let matrix = LedMatrix::new(Some(opts), Some(rt_opts))?;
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

fn send_json(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{}", line);
    let _ = stdout.flush();
}

fn send_audio_volume(volume: u8) {
    send_json(&format!("{{\"type\":\"audio-volume\",\"volume\":{}}}", volume));
}

fn send_audio_play(file: &str) {
    send_json(&format!("{{\"type\":\"audio-play\",\"file\":\"{}\"}}", file));
}

fn send_audio_queue(file: &str) {
    send_json(&format!("{{\"type\":\"audio-queue\",\"file\":\"{}\"}}", file));
}

fn send_audio_stop() {
    send_json("{\"type\":\"audio-stop\"}");
}

fn send_identify_complete() {
    send_json("{\"type\":\"identify-complete\"}");
}

struct Renderer {
    output: Box<dyn LedOutput>,
    backbuffer: Backbuffer,
    visualizations: Vec<Box<dyn Visualization>>,
    state: MatrixState,
    last_queued_audio: Option<&'static str>,
    latitude: f64,
    longitude: f64,
    frame_duration: Duration,
}

impl Renderer {
    fn new(output: Box<dyn LedOutput>, latitude: f64, longitude: f64, fps: u32) -> Self {
        let w = output.width();
        let h = output.height();
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x1234_5678);
        Self {
            output,
            backbuffer: Backbuffer::new(w, h),
            visualizations: create_visualizations(w, h, seed),
            state: MatrixState {
                visualization: 0,
                on: false,
            },
            last_queued_audio: None,
            latitude,
            longitude,
            frame_duration: Duration::from_secs_f64(1.0 / (fps.max(1) as f64)),
        }
    }

    fn apply_state(&mut self, next: MatrixState) {
        let prev = self.state;
        let clamped_viz = if self.visualizations.is_empty() {
            0
        } else {
            next.visualization.min(self.visualizations.len() - 1)
        };
        self.state = MatrixState {
            visualization: clamped_viz,
            on: next.on,
        };

        if !self.state.on {
            self.last_queued_audio = None;
            send_audio_stop();
            self.output.clear();
        } else if !prev.on || prev.visualization != self.state.visualization {
            self.last_queued_audio = None;
            let viz = &self.visualizations[self.state.visualization];
            send_audio_volume(viz.volume());
            if let Some(file) = viz.audio() {
                send_audio_play(file);
            } else {
                send_audio_stop();
            }
        }
    }

    fn run_identify(&mut self) {
        let was_on = self.state.on;
        if was_on {
            self.apply_state(MatrixState {
                visualization: self.state.visualization,
                on: false,
            });
        }

        let mut on_flash = true;
        for _ in 0..=10 {
            if SHUTDOWN.load(Ordering::SeqCst) {
                break;
            }
            if on_flash {
                self.output.fill(255, 255, 255);
            } else {
                self.output.clear();
            }
            on_flash = !on_flash;
            thread::sleep(Duration::from_millis(100));
        }

        self.output.clear();
        if was_on {
            self.apply_state(MatrixState {
                visualization: self.state.visualization,
                on: true,
            });
        }
        send_identify_complete();
    }

    fn render_frame(&mut self, dt_ms: f64) {
        let ctx = FrameContext {
            dt_ms,
            unix_ms: unix_time_ms(),
            tz_offset_secs: local_utc_offset_secs(),
            latitude: self.latitude,
            longitude: self.longitude,
        };
        let viz = &mut self.visualizations[self.state.visualization];
        let queued = viz.run(&mut self.backbuffer, &ctx);
        if let Some(file) = queued {
            if self.last_queued_audio != Some(file) {
                self.last_queued_audio = Some(file);
                send_audio_queue(file);
            }
        }
        self.output.present(self.backbuffer.rgb_buffer());
    }
}

fn create_output(headless: bool, production: bool) -> Box<dyn LedOutput> {
    if headless {
        return Box::new(NullLedOutput::new(MATRIX_WIDTH, MATRIX_HEIGHT));
    }

    #[cfg(all(target_os = "linux", any(target_arch = "arm", target_arch = "aarch64")))]
    {
        match pi_matrix::PiLedOutput::new(MATRIX_WIDTH, MATRIX_HEIGHT, production) {
            Ok(out) => Box::new(out),
            Err(err) => {
                eprintln!("Failed to initialize Raspberry Pi LED matrix: {}", err);
                std::process::exit(1);
            }
        }
    }

    #[cfg(not(all(target_os = "linux", any(target_arch = "arm", target_arch = "aarch64"))))]
    {
        let _ = production;
        eprintln!("Non-Pi platform detected; running with null LED output");
        Box::new(NullLedOutput::new(MATRIX_WIDTH, MATRIX_HEIGHT))
    }
}

fn main() {
    install_signal_handlers();

    let headless = std::env::args().any(|a| a == "--headless");
    let production = std::env::var("NODE_ENV")
        .map(|v| v == "production")
        .unwrap_or(false);
    let latitude: f64 = std::env::var("LUMIERE_LATITUDE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(37.563);
    let longitude: f64 = std::env::var("LUMIERE_LONGITUDE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(-122.3255);
    let fps: u32 = std::env::var("LUMIERE_FPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30);

    let output = create_output(headless, production);
    let mut renderer = Renderer::new(output, latitude, longitude, fps);

    // Clear on initial startup (matching matrix-renderer.ts constructor)
    renderer.output.clear();

    let (tx, rx) = mpsc::channel::<Command>();
    thread::spawn(move || {
        let stdin = io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(text) => {
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    match serde_json::from_str::<IncomingMessage>(trimmed) {
                        Ok(msg) => {
                            if tx.send(Command::Message(msg)).is_err() {
                                break;
                            }
                        }
                        Err(err) => {
                            eprintln!("Error processing message '{}': {}", trimmed, err);
                        }
                    }
                }
                Err(err) => {
                    eprintln!("Error reading stdin: {}", err);
                    break;
                }
            }
        }
        let _ = tx.send(Command::Eof);
    });

    let mut last_frame = Instant::now();
    let mut next_frame = Instant::now();

    while !SHUTDOWN.load(Ordering::SeqCst) {
        if !renderer.state.on {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Command::Message(IncomingMessage::SetState { state })) => {
                    renderer.apply_state(state);
                    last_frame = Instant::now();
                    next_frame = last_frame;
                }
                Ok(Command::Message(IncomingMessage::Identify)) => {
                    renderer.run_identify();
                    last_frame = Instant::now();
                    next_frame = last_frame;
                }
                Ok(Command::Eof) => break,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            continue;
        }

        // Drain any pending commands without blocking.
        loop {
            match rx.try_recv() {
                Ok(Command::Message(IncomingMessage::SetState { state })) => {
                    renderer.apply_state(state);
                }
                Ok(Command::Message(IncomingMessage::Identify)) => {
                    renderer.run_identify();
                    last_frame = Instant::now();
                    next_frame = last_frame;
                }
                Ok(Command::Eof) => {
                    renderer.output.clear();
                    return;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    renderer.output.clear();
                    return;
                }
            }
        }

        if !renderer.state.on || SHUTDOWN.load(Ordering::SeqCst) {
            continue;
        }

        let now = Instant::now();
        let dt_ms = now.duration_since(last_frame).as_secs_f64() * 1000.0;
        last_frame = now;
        renderer.render_frame(dt_ms.min(1000.0));

        next_frame += renderer.frame_duration;
        let after = Instant::now();
        if next_frame > after {
            let wait = next_frame - after;
            match rx.recv_timeout(wait) {
                Ok(Command::Message(IncomingMessage::SetState { state })) => {
                    renderer.apply_state(state);
                }
                Ok(Command::Message(IncomingMessage::Identify)) => {
                    renderer.run_identify();
                    last_frame = Instant::now();
                    next_frame = last_frame;
                }
                Ok(Command::Eof) => break,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            // Fell behind schedule; re-anchor to avoid burst catch-up.
            next_frame = after;
        }
    }

    renderer.output.clear();
}
