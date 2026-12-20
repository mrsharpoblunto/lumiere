use crate::audio::AudioPlayer;
use crate::matrix::MatrixHandle;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

/// Index of the built-in "Connect" Web UI QR code visualization (follows the 4 core scenes).
pub const CONNECT_VIZ_INDEX: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VizState {
    pub visualization: usize,
    pub on: bool,
    pub volume: f64,
}

impl Default for VizState {
    fn default() -> Self {
        Self {
            visualization: CONNECT_VIZ_INDEX,
            on: true,
            volume: 0.5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeSource {
    Web,
    HomeKit,
}

#[derive(Clone, Copy, Debug)]
pub struct VizChangeEvent {
    pub state: VizState,
    pub source: ChangeSource,
}

pub struct VizController {
    state: Mutex<VizState>,
    identifying: Arc<AtomicBool>,
    matrix: MatrixHandle,
    audio: AudioPlayer,
    persist_path: PathBuf,
    events: broadcast::Sender<VizChangeEvent>,
}

impl VizController {
    pub fn new(
        initial_state: VizState,
        identifying: Arc<AtomicBool>,
        matrix: MatrixHandle,
        audio: AudioPlayer,
        persist_dir: &Path,
    ) -> Self {
        let (events, _) = broadcast::channel(64);
        let persist_path = persist_dir.join("viz_state.json");

        audio.master_volume(initial_state.volume);
        matrix.set_state(initial_state.visualization, initial_state.on);

        Self {
            state: Mutex::new(initial_state),
            identifying,
            matrix,
            audio,
            persist_path,
            events,
        }
    }

    pub fn load_persisted_state(persist_dir: &Path) -> VizState {
        let path = persist_dir.join("viz_state.json");
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(state) = serde_json::from_str::<VizState>(&content) {
                return state;
            }
        }
        VizState::default()
    }

    fn save_state(&self, state: VizState) {
        if let Some(parent) = self.persist_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let tmp = self.persist_path.with_extension("json.tmp");
        if let Ok(json) = serde_json::to_string(&state) {
            if fs::write(&tmp, json).is_ok() {
                let _ = fs::rename(&tmp, &self.persist_path);
            }
        }
    }

    pub fn get_state(&self) -> VizState {
        *self.state.lock().unwrap()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<VizChangeEvent> {
        self.events.subscribe()
    }

    pub fn identify(&self) {
        self.identifying.store(true, Ordering::SeqCst);
        self.matrix.identify();
    }

    pub fn toggle_on(&self, source: ChangeSource) -> VizState {
        let mut guard = self.state.lock().unwrap();
        if !self.identifying.load(Ordering::SeqCst) {
            guard.on = !guard.on;
            let state = *guard;
            drop(guard);
            self.matrix.set_state(state.visualization, state.on);
            self.save_state(state);
            let _ = self.events.send(VizChangeEvent { state, source });
            return state;
        }
        *guard
    }

    pub fn set_on(&self, on: bool, source: ChangeSource) -> VizState {
        let mut guard = self.state.lock().unwrap();
        if !self.identifying.load(Ordering::SeqCst) && guard.on != on {
            guard.on = on;
            let state = *guard;
            drop(guard);
            self.matrix.set_state(state.visualization, state.on);
            self.save_state(state);
            let _ = self.events.send(VizChangeEvent { state, source });
            return state;
        }
        *guard
    }

    pub fn set_visualization(&self, visualization: usize, source: ChangeSource) -> VizState {
        let mut guard = self.state.lock().unwrap();
        guard.visualization = visualization;
        let state = *guard;
        drop(guard);
        self.matrix.set_state(state.visualization, state.on);
        self.save_state(state);
        let _ = self.events.send(VizChangeEvent { state, source });
        state
    }

    pub fn set_volume(&self, volume: f64, source: ChangeSource) -> VizState {
        let clamped = volume.clamp(0.0, 1.0);
        let mut guard = self.state.lock().unwrap();
        guard.volume = clamped;
        let state = *guard;
        drop(guard);
        self.audio.master_volume(state.volume);
        self.save_state(state);
        let _ = self.events.send(VizChangeEvent { state, source });
        state
    }

    /// Resets power, visualization, and volume back to factory defaults and removes persisted state.
    pub fn reset_to_defaults(&self, source: ChangeSource) -> VizState {
        let defaults = VizState::default();
        {
            let mut guard = self.state.lock().unwrap();
            *guard = defaults;
        }
        let _ = fs::remove_file(&self.persist_path);
        let _ = fs::remove_file(self.persist_path.with_extension("json.tmp"));
        self.audio.master_volume(defaults.volume);
        self.matrix.set_state(defaults.visualization, defaults.on);
        let _ = self.events.send(VizChangeEvent {
            state: defaults,
            source,
        });
        defaults
    }

    pub fn shutdown(&self) {
        self.matrix.shutdown();
        self.audio.shutdown();
    }
}
