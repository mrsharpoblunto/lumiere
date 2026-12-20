mod ota;
mod render;
mod state;
mod web;

use embedded_svc::wifi::{
    AccessPointConfiguration, AuthMethod, ClientConfiguration, Configuration,
};
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::prelude::Peripherals;
use esp_idf_svc::log::EspLogger;
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::sntp::EspSntp;
use esp_idf_svc::wifi::{BlockingWifi, EspWifi, WifiDeviceId};
use log::{info, warn};
use state::{DeviceMode, SharedState, WifiCommand, WifiNetwork};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use std::time::Duration;

const OTA_CHECK_INTERVAL_SECS: u64 = 6 * 3600;

fn main() -> anyhow::Result<()> {
    esp_idf_svc::sys::link_patches();
    EspLogger::initialize_default();

    info!("Booting PixelHeart ESP32-S3 v{}", ota::APP_VERSION);

    let peripherals = Peripherals::take()?;
    let sys_loop = EspSystemEventLoop::take()?;
    let nvs_part = EspDefaultNvsPartition::take()?;

    let mut wifi = BlockingWifi::wrap(
        EspWifi::new(peripherals.modem, sys_loop.clone(), Some(nvs_part.clone()))?,
        sys_loop,
    )?;

    let mac = wifi
        .wifi()
        .driver()
        .get_mac(WifiDeviceId::Sta)
        .unwrap_or([0, 0, 0, 0, 0x00, 0x01]);
    let uid = format!("{:02x}{:02x}", mac[4], mac[5]);

    let (wifi_tx, wifi_rx) = mpsc::channel::<WifiCommand>();
    let state = SharedState::new(uid, nvs_part, wifi_tx)?;

    // Start 64x32 f32 visualization + QR render loop
    render::spawn_render_thread(Arc::clone(&state), Box::new(render::NullPanelOutput));

    // Start HTTP control + provisioning server (must stay alive for the lifetime of `main`)
    let _http_server = web::start_http_server(Arc::clone(&state))?;

    // Start SNTP for accurate sunrise/sunset & aurora wall-clock time once Wi-Fi connects
    let _sntp = EspSntp::new_default().ok();

    // Boot Wi-Fi: try saved credentials from NVS, otherwise bring up open Setup AP
    if let Some((ssid, pass)) = state.load_wifi_credentials() {
        info!("Attempting saved Wi-Fi '{}'...", ssid);
        *state.mode.lock().unwrap() = DeviceMode::Connecting { ssid: ssid.clone() };
        match connect_sta(&mut wifi, &ssid, &pass) {
            Ok(ip) => {
                info!("Connected to '{}' ({})", ssid, ip);
                *state.mode.lock().unwrap() = DeviceMode::Running {
                    ssid: Some(ssid),
                    ip: Some(ip),
                };
            }
            Err(err) => {
                warn!("Saved Wi-Fi failed ({}); entering Setup AP", err);
                enter_setup_ap(&mut wifi, &state, Some(err));
            }
        }
    } else {
        enter_setup_ap(&mut wifi, &state, None);
    }

    // Background health confirmation + periodic Cloudflare R2 OTA polling thread
    {
        let st = Arc::clone(&state);
        let _ = std::thread::Builder::new()
            .name("ph-ota-loop".into())
            .stack_size(12 * 1024)
            .spawn(move || {
                // Confirm running OTA slot healthy after 30s of stable operation
                std::thread::sleep(Duration::from_secs(30));
                ota::confirm_running_slot_valid();

                loop {
                    if st.is_online()
                        && st.is_auto_update_enabled()
                        && !st.update_in_progress.swap(true, Ordering::SeqCst)
                    {
                        if let Err(err) = ota::check_and_apply_update() {
                            warn!("Scheduled ESP OTA check failed: {}", err);
                        }
                        st.update_in_progress.store(false, Ordering::SeqCst);
                    }
                    std::thread::sleep(Duration::from_secs(OTA_CHECK_INTERVAL_SECS));
                }
            });
    }

    // Main loop handles Wi-Fi provisioning commands (rescan / connect / factory reset)
    loop {
        match wifi_rx.recv_timeout(Duration::from_secs(20)) {
            Ok(WifiCommand::Rescan) => {
                scan_into_state(&mut wifi, &state);
            }
            Ok(WifiCommand::Connect { ssid, password }) => {
                std::thread::sleep(Duration::from_millis(350));
                match connect_sta(&mut wifi, &ssid, &password) {
                    Ok(ip) => {
                        state.save_wifi_credentials(&ssid, &password);
                        info!("Connected to '{}' ({})", ssid, ip);
                        *state.mode.lock().unwrap() = DeviceMode::Running {
                            ssid: Some(ssid),
                            ip: Some(ip),
                        };
                    }
                    Err(err) => {
                        warn!("Wi-Fi connect to '{}' failed: {}", ssid, err);
                        enter_setup_ap(&mut wifi, &state, Some(err));
                    }
                }
            }
            Ok(WifiCommand::FactoryReset) => {
                std::thread::sleep(Duration::from_millis(350));
                info!("Factory reset requested; forgetting Wi-Fi and restarting Setup AP");
                let _ = wifi.disconnect();
                enter_setup_ap(&mut wifi, &state, None);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Periodic Wi-Fi scan while in Setup AP mode
                let in_setup = matches!(*state.mode.lock().unwrap(), DeviceMode::SetupAp { .. });
                if in_setup {
                    scan_into_state(&mut wifi, &state);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    Ok(())
}

fn connect_sta(
    wifi: &mut BlockingWifi<EspWifi<'static>>,
    ssid: &str,
    password: &str,
) -> Result<String, String> {
    let auth_method = if password.is_empty() {
        AuthMethod::None
    } else {
        AuthMethod::WPA2Personal
    };
    let sta_cfg = ClientConfiguration {
        ssid: ssid
            .try_into()
            .map_err(|_| "SSID exceeds 32 bytes".to_string())?,
        password: password
            .try_into()
            .map_err(|_| "password exceeds 64 bytes".to_string())?,
        auth_method,
        ..Default::default()
    };
    let _ = wifi.stop();
    wifi.set_configuration(&Configuration::Client(sta_cfg))
        .map_err(|e| format!("set STA config failed: {:?}", e))?;
    wifi.start()
        .map_err(|e| format!("STA start failed: {:?}", e))?;
    wifi.connect()
        .map_err(|e| format!("Failed to connect to '{}': {:?}", ssid, e))?;
    wifi.wait_netif_up()
        .map_err(|e| format!("DHCP failed on '{}': {:?}", ssid, e))?;

    let ip_info = wifi
        .wifi()
        .sta_netif()
        .get_ip_info()
        .map_err(|e| format!("failed to read STA IP: {:?}", e))?;
    Ok(ip_info.ip.to_string())
}

fn enter_setup_ap(
    wifi: &mut BlockingWifi<EspWifi<'static>>,
    state: &Arc<SharedState>,
    last_error: Option<String>,
) {
    // Configure Mixed (AP + STA) so we can scan nearby networks while hosting the Setup AP.
    let ap_cfg = AccessPointConfiguration {
        ssid: state
            .ap_ssid
            .as_str()
            .try_into()
            .unwrap_or_else(|_| "pixelheart".try_into().unwrap()),
        auth_method: AuthMethod::None,
        max_connections: 4,
        ..Default::default()
    };
    let _ = wifi.stop();
    if let Err(e) = wifi.set_configuration(&Configuration::Mixed(
        ClientConfiguration::default(),
        ap_cfg,
    )) {
        warn!("Failed to set AP+STA config: {:?}", e);
    }
    if let Err(e) = wifi.start() {
        warn!("Failed to start Setup AP: {:?}", e);
    }

    scan_into_state(wifi, state);

    let ap_ip = wifi
        .wifi()
        .ap_netif()
        .get_ip_info()
        .map(|i| i.ip.to_string())
        .unwrap_or_else(|_| "192.168.71.1".to_string());

    info!(
        "Setup AP active: join Wi-Fi '{}' and open http://{}",
        state.ap_ssid, ap_ip
    );
    *state.mode.lock().unwrap() = DeviceMode::SetupAp {
        ap_ssid: state.ap_ssid.clone(),
        ip: ap_ip,
        last_error,
    };
}

fn scan_into_state(wifi: &mut BlockingWifi<EspWifi<'static>>, state: &Arc<SharedState>) {
    {
        let mut g = state.networks.lock().unwrap();
        g.scanning = true;
    }

    let mut best: HashMap<String, WifiNetwork> = HashMap::new();
    if let Ok(aps) = wifi.scan() {
        for ap in aps {
            let ssid = ap.ssid.as_str().trim();
            if ssid.is_empty() || ssid == state.ap_ssid {
                continue;
            }
            // Convert RSSI (-90..-30 dBm) to 0..100%
            let signal = (((ap.signal_strength as i32 + 95) * 100) / 65).clamp(5, 100) as u8;
            let security = match ap.auth_method {
                Some(AuthMethod::None) | None => String::new(),
                Some(other) => format!("{:?}", other),
            };
            let entry = WifiNetwork {
                ssid: ssid.to_string(),
                signal,
                security,
            };
            best.entry(entry.ssid.clone())
                .and_modify(|e| {
                    if entry.signal > e.signal {
                        *e = entry.clone();
                    }
                })
                .or_insert(entry);
        }
    }

    let mut list: Vec<WifiNetwork> = best.into_values().collect();
    list.sort_by(|a, b| b.signal.cmp(&a.signal).then_with(|| a.ssid.cmp(&b.ssid)));

    let mut g = state.networks.lock().unwrap();
    g.scanning = false;
    if !list.is_empty() || g.networks.is_empty() {
        g.networks = list;
    }
}
