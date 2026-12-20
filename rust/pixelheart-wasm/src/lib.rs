use pixelheart_core::backbuffer::Backbuffer;
use pixelheart_core::qr::render_connect_screen;
use pixelheart_core::viz::{
    create_visualizations, DebugParamKind, FrameContext, Visualization,
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn visualization_count() -> usize {
    4
}

#[wasm_bindgen]
pub struct WasmVisualization {
    viz: Box<dyn Visualization>,
    backbuffer: Backbuffer,
}

#[wasm_bindgen]
impl WasmVisualization {
    #[wasm_bindgen(constructor)]
    pub fn new(index: usize, width: usize, height: usize, seed: u32) -> Result<WasmVisualization, JsValue> {
        let mut all = create_visualizations(width, height, seed as u64);
        if index >= all.len() {
            return Err(JsValue::from_str("Visualization index out of range"));
        }
        let viz = all.swap_remove(index);
        Ok(Self {
            viz,
            backbuffer: Backbuffer::new(width, height),
        })
    }

    pub fn name(&self) -> String {
        self.viz.name().to_string()
    }

    pub fn audio(&self) -> Option<String> {
        self.viz.audio().map(|s| s.to_string())
    }

    pub fn volume(&self) -> u8 {
        self.viz.volume()
    }

    pub fn width(&self) -> usize {
        self.backbuffer.width()
    }

    pub fn height(&self) -> usize {
        self.backbuffer.height()
    }

    /// Returns a JSON array describing this visualization's debug parameters.
    pub fn debug_params_json(&self) -> String {
        let params = self.viz.debug_params();
        let mut out = String::from("[");
        for (i, p) in params.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            match p.kind {
                DebugParamKind::Time => {
                    out.push_str(&format!(
                        "{{\"name\":\"{}\",\"type\":\"time\",\"value\":{}}}",
                        p.name, p.value
                    ));
                }
                DebugParamKind::Number {
                    min,
                    max,
                    increment,
                } => {
                    out.push_str(&format!(
                        "{{\"name\":\"{}\",\"type\":\"number\",\"value\":{},\"min\":{},\"max\":{},\"increment\":{}}}",
                        p.name, p.value, min, max, increment
                    ));
                }
            }
        }
        out.push(']');
        out
    }

    pub fn set_debug_param(&mut self, name: &str, value: f64) {
        self.viz.set_debug_param(name, value);
    }

    /// Advances the visualization by one frame and writes RGBA pixels into `rgba_out`.
    /// Returns an optional audio filename to queue.
    pub fn tick(
        &mut self,
        dt_ms: f64,
        unix_ms: f64,
        tz_offset_secs: i32,
        latitude: f64,
        longitude: f64,
        rgba_out: &mut [u8],
    ) -> Option<String> {
        let ctx = FrameContext {
            dt_ms,
            unix_ms,
            tz_offset_secs,
            latitude,
            longitude,
        };
        let queued = self.viz.run(&mut self.backbuffer, &ctx);
        self.backbuffer.write_rgba(rgba_out);
        queued.map(|s| s.to_string())
    }
}

/// Renders the "Connect" Web UI QR code visualization (used only by non-www device control UIs).
#[wasm_bindgen]
pub struct WasmConnectVisualization {
    url: String,
    backbuffer: Backbuffer,
    elapsed_ms: f64,
}

#[wasm_bindgen]
impl WasmConnectVisualization {
    #[wasm_bindgen(constructor)]
    pub fn new(url: &str, width: usize, height: usize) -> Self {
        Self {
            url: url.to_string(),
            backbuffer: Backbuffer::new(width, height),
            elapsed_ms: 0.0,
        }
    }

    pub fn set_url(&mut self, url: &str) {
        self.url = url.to_string();
    }

    pub fn tick(&mut self, dt_ms: f64, rgba_out: &mut [u8]) {
        self.elapsed_ms += dt_ms.clamp(0.0, 250.0);
        // Match the 30 FPS tick cadence of the native LED matrix loop.
        let tick = (self.elapsed_ms / (1000.0 / 30.0)) as u64;
        render_connect_screen(&mut self.backbuffer, &self.url, tick);
        self.backbuffer.write_rgba(rgba_out);
    }
}
