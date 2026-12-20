use crate::controller::{ChangeSource, VizController};
use crate::matrix::{MatrixDisplayMode, MatrixHandle};
use crate::wifi::{detect_local_ipv4, format_http_url, WifiBackend, WifiNetwork, AP_GATEWAY_IP};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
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

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedSetup {
    provisioned: bool,
    ssid: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeviceStatus {
    #[serde(flatten)]
    pub mode: DeviceMode,
    pub uid: String,
    pub version: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct WifiScanSnapshot {
    pub scanning: bool,
    pub networks: Vec<WifiNetwork>,
    pub last_error: Option<String>,
}

struct Inner {
    mode: DeviceMode,
    networks: Vec<WifiNetwork>,
    scanning: bool,
    last_error: Option<String>,
}

pub struct ProvisioningManager {
    uid: String,
    ap_ssid: String,
    wifi: Arc<dyn WifiBackend>,
    matrix: MatrixHandle,
    setup_path: PathBuf,
    http_port: u16,
    scanner_started: AtomicBool,
    on_connected_hook: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    inner: Mutex<Inner>,
}

impl ProvisioningManager {
    pub fn new(
        wifi: Arc<dyn WifiBackend>,
        matrix: MatrixHandle,
        persist_dir: &Path,
        http_port: u16,
        enabled: bool,
    ) -> Arc<Self> {
        let uid = wifi.device_uid();
        let ap_ssid = format!("pixelheart_{}", uid);
        let setup_path = persist_dir.join("setup.json");

        let initial_mode = if !enabled {
            DeviceMode::Running {
                ssid: None,
                ip: detect_local_ipv4(),
            }
        } else {
            DeviceMode::Booting
        };

        Arc::new(Self {
            uid,
            ap_ssid,
            wifi,
            matrix,
            setup_path,
            http_port,
            scanner_started: AtomicBool::new(false),
            on_connected_hook: Mutex::new(None),
            inner: Mutex::new(Inner {
                mode: initial_mode,
                networks: Vec::new(),
                scanning: false,
                last_error: None,
            }),
        })
    }

    pub fn set_on_connected_hook(&self, hook: Box<dyn Fn() + Send + Sync>) {
        *self.on_connected_hook.lock().unwrap() = Some(hook);
    }

    fn format_url(&self, ip: &str) -> String {
        format_http_url(ip, self.http_port)
    }

    fn load_persisted(&self) -> PersistedSetup {
        fs::read_to_string(&self.setup_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save_persisted(&self, setup: &PersistedSetup) {
        if let Some(parent) = self.setup_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let tmp = self.setup_path.with_extension("json.tmp");
        if let Ok(json) = serde_json::to_string(setup) {
            if fs::write(&tmp, json).is_ok() {
                let _ = fs::rename(&tmp, &self.setup_path);
            }
        }
    }

    pub fn status(&self) -> DeviceStatus {
        let mut mode = self.inner.lock().unwrap().mode.clone();
        if let DeviceMode::Running { ref mut ip, .. } = mode {
            if ip.is_none() {
                *ip = detect_local_ipv4();
            }
        }
        DeviceStatus {
            mode,
            uid: self.uid.clone(),
            version: crate::config::APP_VERSION,
        }
    }

    pub fn is_setup_mode(&self) -> bool {
        matches!(
            self.inner.lock().unwrap().mode,
            DeviceMode::SetupAp { .. } | DeviceMode::Connecting { .. }
        )
    }

    pub fn wifi_snapshot(&self) -> WifiScanSnapshot {
        let guard = self.inner.lock().unwrap();
        WifiScanSnapshot {
            scanning: guard.scanning,
            networks: guard.networks.clone(),
            last_error: guard.last_error.clone(),
        }
    }

    /// Runs the boot check: displays "STARTING" while waiting briefly for an existing Wi-Fi
    /// link, then enters normal running mode (showing the default "Connect" QR viz on first
    /// startup, or resuming the user's saved visualization on subsequent reboots/updates).
    /// If no Wi-Fi link is found, starts the `pixelheart_<uid>` Setup AP and periodic scanner.
    pub async fn start_boot_flow(self: &Arc<Self>, enabled: bool) {
        if !enabled {
            self.matrix.set_display_mode(MatrixDisplayMode::Normal);
            return;
        }

        self.matrix.set_display_mode(MatrixDisplayMode::Connecting);

        let persisted = self.load_persisted();
        // Wait up to 15s for NetworkManager to finish connecting to a previously saved Wi-Fi.
        let wait_attempts = if persisted.provisioned { 30 } else { 2 };
        for _ in 0..wait_attempts {
            if let Some((ssid, ip)) = self.wifi.current_client_connection() {
                self.enter_running(ssid, ip);
                return;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }

        self.enter_setup_ap(None).await;
    }

    fn ensure_scanner_started(self: &Arc<Self>) {
        if self.scanner_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(20));
            interval.tick().await; // initial scan already happened before AP start
            loop {
                interval.tick().await;
                let in_setup = matches!(
                    mgr.inner.lock().unwrap().mode,
                    DeviceMode::SetupAp { .. }
                );
                if in_setup {
                    mgr.scan_once().await;
                }
            }
        });
    }

    async fn enter_setup_ap(self: &Arc<Self>, last_error: Option<String>) {
        // Scan BEFORE bringing up the AP so single-radio Broadcom Wi-Fi gets a full SSID list.
        self.scan_once().await;

        let wifi = Arc::clone(&self.wifi);
        let ssid = self.ap_ssid.clone();
        let ap_res = tokio::task::spawn_blocking(move || wifi.start_ap(&ssid, AP_GATEWAY_IP)).await;
        if let Ok(Err(err)) = ap_res {
            eprintln!("Warning: failed to start Setup AP '{}': {}", self.ap_ssid, err);
        }

        {
            let mut guard = self.inner.lock().unwrap();
            guard.last_error = last_error.clone();
            guard.mode = DeviceMode::SetupAp {
                ap_ssid: self.ap_ssid.clone(),
                ip: AP_GATEWAY_IP.into(),
                last_error,
            };
        }

        let setup_url = self.format_url(AP_GATEWAY_IP);
        eprintln!(
            "Provisioning mode active: scan SETUP QR to join Wi-Fi '{}' (portal at {})",
            self.ap_ssid, setup_url
        );
        self.matrix
            .set_display_mode(MatrixDisplayMode::SetupQr(self.ap_ssid.clone()));
        self.ensure_scanner_started();
    }

    fn enter_running(&self, ssid: String, ip: String) {
        self.save_persisted(&PersistedSetup {
            provisioned: true,
            ssid: Some(ssid.clone()),
        });

        let control_url = self.format_url(&ip);
        {
            let mut guard = self.inner.lock().unwrap();
            guard.last_error = None;
            guard.mode = DeviceMode::Running {
                ssid: Some(ssid.clone()),
                ip: Some(ip.clone()),
            };
        }

        eprintln!(
            "Connected to Wi-Fi '{}' ({}); control UI at {}",
            ssid, ip, control_url
        );
        self.matrix.set_connect_url(control_url);
        self.matrix.set_display_mode(MatrixDisplayMode::Normal);

        if let Some(ref hook) = *self.on_connected_hook.lock().unwrap() {
            hook();
        }
    }

    /// Dismisses the post-connect QR code and hands the LED matrix back to visualizations.
    pub fn dismiss_connected_qr(&self) {
        let mut guard = self.inner.lock().unwrap();
        if let DeviceMode::ConnectedQr { ssid, ip } = guard.mode.clone() {
            guard.mode = DeviceMode::Running {
                ssid: Some(ssid),
                ip: Some(ip),
            };
            drop(guard);
            self.matrix.set_display_mode(MatrixDisplayMode::Normal);
        }
    }

    pub async fn scan_once(self: &Arc<Self>) {
        {
            let mut guard = self.inner.lock().unwrap();
            if guard.scanning {
                return;
            }
            guard.scanning = true;
        }

        let wifi = Arc::clone(&self.wifi);
        let exclude = self.ap_ssid.clone();
        let res = tokio::task::spawn_blocking(move || wifi.scan_networks(Some(&exclude))).await;

        let mut guard = self.inner.lock().unwrap();
        guard.scanning = false;
        if let Ok(Ok(list)) = res {
            // Keep prior non-empty scan results if AP mode momentarily returned empty.
            if !list.is_empty() || guard.networks.is_empty() {
                guard.networks = list;
            }
        }
    }

    /// Spawns a non-blocking Wi-Fi connection attempt (returns immediately so the HTTP
    /// client receives 202 Accepted before the AP drops).
    pub fn start_connect(self: &Arc<Self>, ssid: String, password: String) {
        {
            let mut guard = self.inner.lock().unwrap();
            guard.last_error = None;
            guard.mode = DeviceMode::Connecting { ssid: ssid.clone() };
        }
        self.matrix.set_display_mode(MatrixDisplayMode::Connecting);

        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            // Give the HTTP 202 response a moment to flush before dropping the AP.
            tokio::time::sleep(Duration::from_millis(300)).await;

            let wifi = Arc::clone(&mgr.wifi);
            let target_ssid = ssid.clone();
            let target_pw = password.clone();
            let result = tokio::task::spawn_blocking(move || {
                wifi.connect(&target_ssid, &target_pw, Duration::from_secs(25))
            })
            .await;

            match result {
                Ok(Ok(ip)) => {
                    mgr.enter_running(ssid, ip);
                }
                Ok(Err(err)) => {
                    eprintln!("Wi-Fi connection failed: {}", err);
                    mgr.enter_setup_ap(Some(err)).await;
                }
                Err(join_err) => {
                    eprintln!("Wi-Fi connect task panicked: {}", join_err);
                    mgr.enter_setup_ap(Some("Internal Wi-Fi error".into()))
                        .await;
                }
            }
        });
    }

    /// Forgets saved Wi-Fi credentials, clears persisted settings & HomeKit pairing data,
    /// resets controller state to factory defaults, and re-enters Setup AP + QR mode.
    /// Returns the setup AP SSID (`pixelheart_<uid>`) immediately so the HTTP caller can
    /// display reconnect instructions before Wi-Fi drops.
    pub fn factory_reset(
        self: &Arc<Self>,
        persist_dir: PathBuf,
        controller: Arc<VizController>,
    ) -> String {
        let ap_ssid = self.ap_ssid.clone();

        // Reset visualization state immediately so the matrix + clients reflect defaults.
        controller.reset_to_defaults(ChangeSource::Web);

        // Clear persisted user state (keeping OTA partition metadata intact).
        for file in [
            "setup.json",
            "setup.json.tmp",
            "viz_state.json",
            "viz_state.json.tmp",
            "update_settings.json",
            "update_settings.json.tmp",
            "bad_versions.json",
            "pending_update.json",
        ] {
            let _ = fs::remove_file(persist_dir.join(file));
        }
        let _ = fs::remove_dir_all(persist_dir.join("homekit"));

        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            // Let HTTP 202 Accepted flush to the browser before dropping the current Wi-Fi link.
            tokio::time::sleep(Duration::from_millis(350)).await;
            let wifi = Arc::clone(&mgr.wifi);
            if let Ok(Err(err)) = tokio::task::spawn_blocking(move || wifi.forget_wifi()).await {
                eprintln!("Warning: forget_wifi returned error during factory reset: {}", err);
            }
            eprintln!("Factory reset complete; returning to setup AP mode");
            mgr.enter_setup_ap(None).await;
        });

        ap_ssid
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::AudioPlayer;
    use crate::controller::VizState;
    use crate::matrix::spawn_matrix_thread;
    use crate::wifi::MockWifiBackend;

    #[tokio::test]
    async fn factory_reset_forgets_wifi_clears_persist_and_reenters_setup_ap() {
        let tmp = std::env::temp_dir().join(format!("ph-reset-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("homekit")).unwrap();
        fs::write(tmp.join("homekit/pairing.json"), "{}").unwrap();
        fs::write(tmp.join("setup.json"), r#"{"provisioned":true,"ssid":"HomeWiFi"}"#).unwrap();

        let identifying = Arc::new(AtomicBool::new(false));
        let audio = AudioPlayer::new(0.8, tmp.clone(), "true".into(), "true".into());
        let (matrix, join) = spawn_matrix_thread(
            true,
            false,
            37.563,
            -122.3255,
            10,
            80,
            audio.clone(),
            Arc::clone(&identifying),
        )
        .unwrap();

        let ctrl = Arc::new(VizController::new(
            VizState {
                visualization: 2,
                on: true,
                volume: 0.9,
            },
            identifying,
            matrix.clone(),
            audio,
            &tmp,
        ));

        let wifi = Arc::new(MockWifiBackend::new(
            "a1b2".into(),
            "secret".into(),
            "192.168.1.50".into(),
        ));
        wifi.connect("HomeWiFi", "secret", Duration::from_secs(5))
            .unwrap();
        assert!(wifi.current_client_connection().is_some());

        let prov = ProvisioningManager::new(wifi.clone(), matrix, &tmp, 80, true);
        let ap_ssid = prov.factory_reset(tmp.clone(), Arc::clone(&ctrl));
        assert_eq!(ap_ssid, "pixelheart_a1b2");

        // Controller resets immediately to defaults
        assert_eq!(ctrl.get_state(), VizState::default());
        assert!(!tmp.join("setup.json").exists());
        assert!(!tmp.join("homekit").exists());

        // Wait for async forget_wifi + enter_setup_ap
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(wifi.current_client_connection().is_none());
        match prov.status().mode {
            DeviceMode::SetupAp { ap_ssid, .. } => assert_eq!(ap_ssid, "pixelheart_a1b2"),
            other => panic!("expected SetupAp after factory reset, got {:?}", other),
        }

        ctrl.shutdown();
        let _ = join.join();
        let _ = fs::remove_dir_all(&tmp);
    }
}
