//! Shared runtime state and NVS persistence for PixelHeart ESP32-S3.

use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs, NvsDefault};
use log::warn;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const NVS_NAMESPACE: &str = "pixelheart";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VizState {
    pub visualization: usize,
    pub on: bool,
    pub volume: f64,
}

impl Default for VizState {
    fn default() -> Self {
        Self {
            visualization: 4, // Default to "Connect" QR visualization on first startup / factory reset
            on: true,
            volume: 0.5,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum DeviceMode {
    Booting,
    SetupAp {
        ap_ssid: String,
        ip: String,
        last_error: Option<String>,
    },
    Connecting {
        ssid: String,
    },
    #[allow(dead_code)]
    ConnectedQr {
        ssid: String,
        ip: String,
    },
    Running {
        ssid: Option<String>,
        ip: Option<String>,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct DeviceStatus {
    #[serde(flatten)]
    pub mode: DeviceMode,
    pub uid: String,
    pub version: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    pub security: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct WifiScanSnapshot {
    pub scanning: bool,
    pub networks: Vec<WifiNetwork>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug)]
pub enum WifiCommand {
    Rescan,
    Connect { ssid: String, password: String },
    FactoryReset,
}

pub struct SharedState {
    pub uid: String,
    pub ap_ssid: String,
    pub viz: Mutex<VizState>,
    pub mode: Mutex<DeviceMode>,
    pub networks: Mutex<WifiScanSnapshot>,
    pub nvs: Mutex<EspNvs<NvsDefault>>,
    pub wifi_cmd_tx: Mutex<std::sync::mpsc::Sender<WifiCommand>>,
    pub update_in_progress: Arc<AtomicBool>,
    pub auto_update: AtomicBool,
}

impl SharedState {
    pub fn new(
        uid: String,
        nvs_part: EspDefaultNvsPartition,
        wifi_cmd_tx: std::sync::mpsc::Sender<WifiCommand>,
    ) -> anyhow::Result<Arc<Self>> {
        let nvs = EspNvs::new(nvs_part, NVS_NAMESPACE, true)?;
        let viz = load_viz_state(&nvs);
        let auto_update = nvs.get_u8("auto_upd").ok().flatten().map(|v| v != 0).unwrap_or(true);
        let ap_ssid = format!("pixelheart_{}", uid);

        Ok(Arc::new(Self {
            uid,
            ap_ssid,
            viz: Mutex::new(viz),
            mode: Mutex::new(DeviceMode::Booting),
            networks: Mutex::new(WifiScanSnapshot {
                scanning: false,
                networks: Vec::new(),
                last_error: None,
            }),
            nvs: Mutex::new(nvs),
            wifi_cmd_tx: Mutex::new(wifi_cmd_tx),
            update_in_progress: Arc::new(AtomicBool::new(false)),
            auto_update: AtomicBool::new(auto_update),
        }))
    }

    pub fn load_wifi_credentials(&self) -> Option<(String, String)> {
        let nvs = self.nvs.lock().unwrap();
        let mut ssid_buf = [0u8; 64];
        let mut pass_buf = [0u8; 96];
        let ssid = nvs.get_str("wifi_ssid", &mut ssid_buf).ok()??.to_string();
        if ssid.is_empty() {
            return None;
        }
        let pass = nvs
            .get_str("wifi_pass", &mut pass_buf)
            .ok()
            .flatten()
            .unwrap_or("")
            .to_string();
        Some((ssid, pass))
    }

    pub fn save_wifi_credentials(&self, ssid: &str, password: &str) {
        let mut nvs = self.nvs.lock().unwrap();
        if let Err(e) = nvs.set_str("wifi_ssid", ssid) {
            warn!("Failed to persist wifi_ssid: {:?}", e);
        }
        if let Err(e) = nvs.set_str("wifi_pass", password) {
            warn!("Failed to persist wifi_pass: {:?}", e);
        }
    }

    pub fn save_viz_state(&self, state: VizState) {
        let nvs = self.nvs.lock().unwrap();
        let _ = nvs.set_u8("viz_idx", state.visualization as u8);
        let _ = nvs.set_u8("viz_on", u8::from(state.on));
        let _ = nvs.set_u8("viz_vol", (state.volume.clamp(0.0, 1.0) * 100.0).round() as u8);
    }

    pub fn is_auto_update_enabled(&self) -> bool {
        self.auto_update.load(Ordering::SeqCst)
    }

    pub fn set_auto_update_enabled(&self, enabled: bool) {
        self.auto_update.store(enabled, Ordering::SeqCst);
        let nvs = self.nvs.lock().unwrap();
        let _ = nvs.set_u8("auto_upd", u8::from(enabled));
    }

    pub fn clear_nvs_factory(&self) {
        self.auto_update.store(true, Ordering::SeqCst);
        let mut nvs = self.nvs.lock().unwrap();
        let _ = nvs.remove("wifi_ssid");
        let _ = nvs.remove("wifi_pass");
        let _ = nvs.remove("viz_idx");
        let _ = nvs.remove("viz_on");
        let _ = nvs.remove("viz_vol");
        let _ = nvs.remove("auto_upd");
    }

    pub fn status(&self) -> DeviceStatus {
        DeviceStatus {
            mode: self.mode.lock().unwrap().clone(),
            uid: self.uid.clone(),
            version: crate::ota::APP_VERSION,
        }
    }

    pub fn is_online(&self) -> bool {
        matches!(
            *self.mode.lock().unwrap(),
            DeviceMode::ConnectedQr { .. } | DeviceMode::Running { .. }
        )
    }

    pub fn dismiss_connected_qr(&self) {
        let mut mode = self.mode.lock().unwrap();
        if let DeviceMode::ConnectedQr { ssid, ip } = mode.clone() {
            *mode = DeviceMode::Running {
                ssid: Some(ssid),
                ip: Some(ip),
            };
        }
    }

    pub fn send_wifi_cmd(&self, cmd: WifiCommand) {
        if let Ok(tx) = self.wifi_cmd_tx.lock() {
            let _ = tx.send(cmd);
        }
    }
}

fn load_viz_state(nvs: &EspNvs<NvsDefault>) -> VizState {
    let mut state = VizState::default();
    if let Ok(Some(idx)) = nvs.get_u8("viz_idx") {
        state.visualization = (idx as usize).min(4);
    }
    if let Ok(Some(on)) = nvs.get_u8("viz_on") {
        state.on = on != 0;
    }
    if let Ok(Some(vol)) = nvs.get_u8("viz_vol") {
        state.volume = (vol as f64 / 100.0).clamp(0.0, 1.0);
    }
    state
}
