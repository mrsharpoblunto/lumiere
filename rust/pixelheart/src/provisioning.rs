use crate::matrix::{MatrixDisplayMode, MatrixHandle};
use crate::wifi::{WifiBackend, WifiNetwork, AP_GATEWAY_IP};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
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
                ip: None,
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
        if self.http_port == 80 {
            format!("http://{}", ip)
        } else {
            format!("http://{}:{}", ip, self.http_port)
        }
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
        let guard = self.inner.lock().unwrap();
        DeviceStatus {
            mode: guard.mode.clone(),
            uid: self.uid.clone(),
            version: env!("CARGO_PKG_VERSION"),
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

    /// Runs the boot check: waits briefly for an existing Wi-Fi link if provisioned,
    /// otherwise starts the `pixelheart_<uid>` Setup AP and periodic scanner.
    pub async fn start_boot_flow(self: &Arc<Self>, enabled: bool) {
        if !enabled {
            self.matrix.set_display_mode(MatrixDisplayMode::Normal);
            return;
        }

        let persisted = self.load_persisted();
        // Wait up to 15s for NetworkManager to finish connecting to a previously saved Wi-Fi.
        let wait_attempts = if persisted.provisioned { 30 } else { 2 };
        for _ in 0..wait_attempts {
            if let Some((ssid, ip)) = self.wifi.current_client_connection() {
                self.enter_connected_qr(ssid, ip);
                return;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }

        self.enter_setup_ap(None).await;

        // Background scanner: periodically refreshes Wi-Fi list while in SetupAp mode.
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
            "Provisioning mode active: join Wi-Fi '{}' and open {}",
            self.ap_ssid, setup_url
        );
        self.matrix
            .set_display_mode(MatrixDisplayMode::SetupQr(setup_url));
    }

    fn enter_connected_qr(&self, ssid: String, ip: String) {
        self.save_persisted(&PersistedSetup {
            provisioned: true,
            ssid: Some(ssid.clone()),
        });

        let control_url = self.format_url(&ip);
        {
            let mut guard = self.inner.lock().unwrap();
            guard.last_error = None;
            guard.mode = DeviceMode::ConnectedQr {
                ssid: ssid.clone(),
                ip: ip.clone(),
            };
        }

        eprintln!(
            "Connected to Wi-Fi '{}' ({}); showing control QR for {}",
            ssid, ip, control_url
        );
        self.matrix
            .set_display_mode(MatrixDisplayMode::ConnectedQr(control_url));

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
                    mgr.enter_connected_qr(ssid, ip);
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
}
